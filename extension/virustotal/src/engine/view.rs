use super::{Guest, Out, Process, Upload, UploadPhase};
use crate::model::{INTERVAL, Record};
use heresia_api::api::{
    Capability, Cell, Item, MAX_CELLS, Node, Operation, Placement, ProcessRef, Tone,
};
use serde_json::Value;

const CELLS_PER_TURN: usize = 256;

/// A column frame prepared over several turns, for exactly the rows that get a cell.
pub(super) struct CellDraft {
    frame: Vec<u8>,
    rows: Vec<ProcessRef>,
    next: usize,
    position: usize,
    written: usize,
}

impl Guest {
    fn active_upload(&self, row: &Process) -> Option<&Upload> {
        self.uploads.get(&row.info.process).or_else(|| {
            let sha = &row.hash.as_ref()?.as_ref().ok()?.sha256;
            self.uploads
                .values()
                .find(|upload| upload.hash.as_ref().is_some_and(|hash| &hash.sha256 == sha))
        })
    }

    fn cell_state(
        &self,
        row: &Process,
        now: u64,
        position: &mut usize,
    ) -> (String, Option<Tone>, bool) {
        if let Some(upload) = self.active_upload(row) {
            let text = if let Some((done, total)) = upload.engines {
                format!("{done}/{total}")
            } else if upload.sending.is_some() {
                "uploading".into()
            } else if matches!(upload.phase, UploadPhase::Analysis(_)) {
                "analysing".into()
            } else {
                "waiting".into()
            };
            return (text, None, true);
        }
        let Some(hash) = &row.hash else {
            return if self.hash_granted() {
                (String::new(), None, true)
            } else {
                ("—".into(), None, false)
            };
        };
        let Ok(hash) = hash else {
            return ("—".into(), None, false);
        };
        if let Some(record) = self.cache.get(&hash.sha256) {
            let (text, tone) = report_cell(
                record,
                !record.fresh(now) || self.failed.contains(&hash.sha256),
            );
            return (text, tone, false);
        }
        let pending = self
            .requests
            .values()
            .any(|call| call.task.sha() == Some(&hash.sha256));
        if pending
            || self.keyed && self.fill && self.online_granted() && self.automatic(&hash.sha256, now)
        {
            *position += 1;
            let wait = *position as u64 * (INTERVAL / 1000);
            let queue = if wait < 60 {
                format!("queued · {wait}s")
            } else {
                format!("queued · ~{}m", wait.div_ceil(60))
            };
            return (queue, None, true);
        }
        ("—".into(), None, false)
    }

    pub(super) fn prepare_cells(&mut self, now: u64, tick: bool) -> Option<Vec<u8>> {
        if !self.grants.contains(&Capability::ProcessColumn) {
            self.cell_draft = None;
            return None;
        }
        let mut draft = if let Some(draft) = self.cell_draft.take() {
            draft
        } else if tick && std::mem::take(&mut self.dirty) {
            CellDraft {
                frame: br#"{"op":"set-cells","column":"reputation","cells":["#.to_vec(),
                rows: self.cell_rows(),
                next: 0,
                position: 0,
                written: 0,
            }
        } else {
            return None;
        };
        let mut row = Vec::new();
        // Set-cells replaces the column in one operation. Prepare its bounded
        // wire frame over several turns without requiring a larger guest budget.
        let mut step = 0;
        while let Some(process) = draft.rows.get(draft.next).cloned() {
            if draft.written == MAX_CELLS {
                break;
            }
            if step == CELLS_PER_TURN {
                self.cell_draft = Some(draft);
                return None;
            }
            step += 1;
            let Some(info) = self.processes.get(&process) else {
                draft.next += 1;
                continue;
            };
            let (text, tone, busy) = self.cell_state(info, now, &mut draft.position);
            row.clear();
            serde_json::to_writer(
                &mut row,
                &Cell {
                    process,
                    text,
                    tone,
                    busy,
                },
            )
            .ok()?;
            if draft.frame.len() + row.len() + 3 >= heresia_api::MAX_FRAME_BYTES {
                break;
            }
            if draft.written != 0 {
                draft.frame.push(b',');
            }
            draft.frame.extend_from_slice(&row);
            draft.written += 1;
            draft.next += 1;
        }
        draft.frame.extend_from_slice(b"]}");
        Some(draft.frame)
    }

    pub(super) fn render_details(&self, now: u64, out: &mut Out) {
        if !self.grants.contains(&Capability::InspectorTab) {
            return;
        }
        let mut elements = Vec::new();
        if !self.hash_granted() {
            elements.push(text("Allow process data and executable access in Settings → Permissions to calculate SHA-256.", Some(Tone::Warn), false));
        } else if !self.keyed {
            elements.push(text("Offline · only cached reports are shown. Set an API key in Settings → Extensions for online lookups.", None, true));
        } else if !self.online_granted() {
            elements.push(text("Online lookups require network and private storage access in Settings → Permissions.", Some(Tone::Warn), false));
        }
        if let Some(info) = &self.selected {
            let mut fields = vec![(
                "Executable".into(),
                info.executable
                    .as_ref()
                    .map(|path| {
                        path.chars()
                            .filter(|ch| !ch.is_control())
                            .take(1024)
                            .collect()
                    })
                    .unwrap_or_else(|| "Not accessible".into()),
            )];
            let row = self.processes.get(&info.process);
            let hash = row.and_then(|row| row.hash.as_ref());
            if let Some(Ok(hash)) = hash {
                fields.push(("SHA-256".into(), hash.sha256.clone()));
                match self.cache.get(&hash.sha256) {
                    Some(record) => describe(record, now, &mut fields),
                    None => {
                        let reason = if self.failed.contains(&hash.sha256) {
                            "Lookup failed"
                        } else if self
                            .requests
                            .values()
                            .any(|call| call.task.sha() == Some(&hash.sha256))
                        {
                            "Waiting for the request budget"
                        } else {
                            "Not in the local cache"
                        };
                        fields.push(("Result".into(), reason.into()));
                    }
                }
            } else if let Some(Err(())) = hash {
                fields.push((
                    "SHA-256".into(),
                    if info.executable.is_none() {
                        "Unavailable: the process has no accessible executable"
                    } else {
                        "Unavailable: the executable cannot be read or is larger than 512 MiB"
                    }
                    .into(),
                ));
            }
            elements.push(Node::Fields { pairs: fields });
            if hash.is_some_and(Result::is_ok)
                && let Some(row) = row
            {
                let upload = self.active_upload(row);
                if let Some(upload) = upload {
                    elements.push(match upload.engines {
                        Some((done, total)) => progress(
                            format!("Analysis: {done} of {total} engines reported"),
                            done,
                            total,
                        ),
                        None => text(
                            format!("Upload: {}", upload.stage),
                            Some(Tone::Accent),
                            false,
                        ),
                    });
                }
                if let Ok(target) = serde_json::to_value(info) {
                    let enabled = self.hash_granted() && self.keyed && self.online_granted();
                    elements.push(Node::Row {
                        c: vec![
                            button(
                                if self.keyed {
                                    "Look up again"
                                } else {
                                    "Look up (needs API key)"
                                },
                                "lookup",
                                target.clone(),
                                enabled,
                            ),
                            button(
                                if upload.is_some() {
                                    "Analysing…"
                                } else {
                                    "Upload for analysis"
                                },
                                "upload",
                                target,
                                enabled && upload.is_none(),
                            ),
                        ],
                    });
                }
            }
            elements.push(text("Lookups send only the hash. Upload sends the file itself, only when you choose it.", None, true));
        } else {
            elements.push(text("Select a process.", None, true));
        }
        out.push(item(
            "details",
            Placement::InspectorTab,
            "Reputation",
            elements,
        ));
    }

    pub(super) fn render_uploads(&self, out: &mut Out) {
        if !self.grants.contains(&Capability::Status) {
            return;
        }
        if self.uploads.is_empty() {
            out.push(Operation::Remove {
                id: "uploads".into(),
            });
        } else {
            let elements = self
                .uploads
                .values()
                .map(|upload| match upload.engines {
                    Some((done, total)) => progress(
                        format!("{} · {done}/{total} engines", upload.name),
                        done,
                        total,
                    ),
                    None => text(
                        format!("{} · {}", upload.name, upload.stage),
                        Some(Tone::Accent),
                        false,
                    ),
                })
                .collect();
            out.push(item(
                "uploads",
                Placement::Status,
                "VirusTotal uploads",
                elements,
            ));
        }
    }
}

fn report_cell(record: Record, stale: bool) -> (String, Option<Tone>) {
    if let Some(analysis) = record.analysis {
        let (flagged, total, malicious) = analysis.counts();
        let tone = if malicious {
            Tone::Bad
        } else if flagged > 0 || analysis.partial() {
            // A verdict category this version cannot read could be a detection: never claim clean.
            Tone::Warn
        } else {
            Tone::Good
        };
        (
            format!(
                "{flagged}/{total}{}{}",
                if analysis.partial() { " · ?" } else { "" },
                if stale { " · stale" } else { "" }
            ),
            Some(tone),
        )
    } else {
        ("no VT report".into(), None)
    }
}

fn describe(record: Record, now: u64, fields: &mut Vec<(String, String)>) {
    if let Some(analysis) = record.analysis {
        let (flagged, total, _) = analysis.counts();
        fields.push((
            "Detections".into(),
            format!("{flagged} of {total} engines flagged it"),
        ));
        if analysis.partial() {
            fields.push((
                "Note".into(),
                "Some engines answered in categories this version does not recognise; check the \
                 report on VirusTotal before trusting it."
                    .into(),
            ));
        }
        if let Some(date) =
            std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(analysis.date))
        {
            fields.push(("Last analysis".into(), httpdate::fmt_http_date(date)));
        }
        fields.push((
            "Cached".into(),
            format!("{} min ago", now.saturating_sub(record.fetched) / 60_000),
        ));
    } else {
        fields.push((
            "Result".into(),
            "VirusTotal has no report for this SHA-256: the file was never submitted (common for \
             self-built or private programs). Use \"Upload to VirusTotal for analysis\" to submit it."
                .into(),
        ));
    }
}

fn item(id: &str, placement: Placement, title: &str, elements: Vec<Node>) -> Operation {
    Operation::Upsert {
        item: Item {
            id: id.into(),
            placement,
            title: title.into(),
            elements,
            side: None,
            views: vec![],
            order: 0,
            width: None,
        },
    }
}

fn text(text: impl Into<String>, tone: Option<Tone>, weak: bool) -> Node {
    Node::Text {
        text: text.into(),
        tone,
        weak,
        mono: false,
    }
}

fn progress(label: String, done: u64, total: u64) -> Node {
    Node::Progress {
        label,
        value: done.min(total) as f64,
        total: total.max(1) as f64,
    }
}

fn button(text: &str, action: &str, target: Value, enabled: bool) -> Node {
    Node::Button {
        text: text.into(),
        action: action.into(),
        target,
        enabled,
    }
}
