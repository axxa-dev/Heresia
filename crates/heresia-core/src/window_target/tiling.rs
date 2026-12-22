//! Whose window is at a place of the screen, as the desktop itself says it: Sway over its i3-style socket and
//! Hyprland over its request socket. Both answer with the windows they show, where they are and which process
//! each belongs to; the press comes from [`super::overlay`].
//!
//! What a desktop answers is not trusted: it is read within a time and a size, and a window is named only when
//! the answer says so in the expected shape.
use super::{LOST, NOT_A_WINDOW, overlay::Press};
use serde_json::Value;
use std::{
    io::{Read as _, Write as _},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Duration,
};

/// For one answer of the desktop, on a machine that may be busy.
const ANSWER: Duration = Duration::from_secs(2);
/// More than the tree of a crowded desktop; a longer answer is not read.
const ANSWER_BYTES: u64 = 8 * 1024 * 1024;
/// How deep a desktop nests its containers at most, far beyond what a person builds.
const DEPTH: usize = 64;

/// The desktop that can be asked, from this session's environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Desktop {
    Sway(PathBuf),
    Hyprland(PathBuf),
}

/// The desktop of this session, when it is one that names its windows and its socket is there.
pub(super) fn desktop() -> Option<Desktop> {
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if let Some(socket) = absolute("SWAYSOCK").filter(|socket| socket.exists()) {
        return Some(Desktop::Sway(socket));
    }
    let instance = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    // A name of one path component, never a way out of the runtime directory.
    if instance.is_empty() || instance.contains(['/', '\0']) || instance.starts_with('.') {
        return None;
    }
    let socket = absolute("XDG_RUNTIME_DIR")?
        .join("hypr")
        .join(instance)
        .join(".socket.sock");
    socket.exists().then_some(Desktop::Hyprland(socket))
}

/// The process and the title of the window at `press`.
pub(super) fn window_at(desktop: &Desktop, press: &Press) -> Result<(u32, String), &'static str> {
    match desktop {
        Desktop::Sway(socket) => {
            let tree = sway_tree(socket).ok_or(LOST)?;
            sway_window(&tree, press).ok_or(NOT_A_WINDOW)
        }
        Desktop::Hyprland(socket) => {
            let monitors = hyprland_answer(socket, "j/monitors").ok_or(LOST)?;
            let clients = hyprland_answer(socket, "j/clients").ok_or(LOST)?;
            hyprland_window(&monitors, &clients, press).ok_or(NOT_A_WINDOW)
        }
    }
}

/// The process and the title of the window that has the keyboard.
pub(super) fn current(desktop: &Desktop) -> Option<(u32, String)> {
    match desktop {
        Desktop::Sway(socket) => sway_focused(&sway_tree(socket)?, 0),
        Desktop::Hyprland(socket) => {
            let client = hyprland_answer(socket, "j/activewindow")?;
            Some((
                client.get("pid").and_then(process)?,
                title(&client, "title"),
            ))
        }
    }
}

/// The title under `key`: empty for a window that has none.
fn title(window: &Value, key: &str) -> String {
    let title = window.get(key).and_then(Value::as_str);
    title.unwrap_or_default().to_owned()
}

/// The window under `node` Sway says has the keyboard. A container of several can have it as well, and is no window.
fn sway_focused(node: &Value, depth: usize) -> Option<(u32, String)> {
    if depth > DEPTH {
        return None;
    }
    if node.get("focused").and_then(Value::as_bool) == Some(true) {
        return Some((node.get("pid").and_then(process)?, title(node, "name")));
    }
    ["nodes", "floating_nodes"]
        .into_iter()
        .flat_map(|key| children(node, key))
        .find_map(|child| sway_focused(child, depth + 1))
}

fn connect(socket: &Path) -> Option<UnixStream> {
    let stream = UnixStream::connect(socket).ok()?;
    stream.set_read_timeout(Some(ANSWER)).ok()?;
    stream.set_write_timeout(Some(ANSWER)).ok()?;
    Some(stream)
}

/// Sway's layout tree: one `GET_TREE` message of the i3 protocol, which frames a message as the word `i3-ipc`,
/// its length and its type in the machine's byte order.
fn sway_tree(socket: &Path) -> Option<Value> {
    const MAGIC: &[u8; 6] = b"i3-ipc";
    const GET_TREE: u32 = 4;
    let mut stream = connect(socket)?;
    let mut message = MAGIC.to_vec();
    message.extend(0_u32.to_ne_bytes());
    message.extend(GET_TREE.to_ne_bytes());
    stream.write_all(&message).ok()?;
    let mut header = [0; 14];
    stream.read_exact(&mut header).ok()?;
    let (magic, rest) = header.split_at(6);
    let length = u64::from(u32::from_ne_bytes(rest[..4].try_into().ok()?));
    let kind = u32::from_ne_bytes(rest[4..].try_into().ok()?);
    if magic != MAGIC || kind != GET_TREE || length > ANSWER_BYTES {
        return None;
    }
    let mut body = Vec::new();
    stream.take(length).read_to_end(&mut body).ok()?;
    (body.len() as u64 == length)
        .then(|| serde_json::from_slice(&body).ok())
        .flatten()
}

/// One request to Hyprland: the request is written, the answer is everything until the desktop closes.
fn hyprland_answer(socket: &Path, request: &str) -> Option<Value> {
    let mut stream = connect(socket)?;
    stream.write_all(request.as_bytes()).ok()?;
    let mut body = Vec::new();
    stream.take(ANSWER_BYTES + 1).read_to_end(&mut body).ok()?;
    (body.len() as u64 <= ANSWER_BYTES)
        .then(|| serde_json::from_slice(&body).ok())
        .flatten()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Rect {
    fn holds(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

fn rect(value: &Value) -> Option<Rect> {
    Some(Rect {
        x: value.get("x")?.as_f64()?,
        y: value.get("y")?.as_f64()?,
        width: value.get("width")?.as_f64()?,
        height: value.get("height")?.as_f64()?,
    })
}

fn process(value: &Value) -> Option<u32> {
    u32::try_from(value.as_i64()?).ok().filter(|&pid| pid > 0)
}

fn children<'a>(node: &'a Value, key: &str) -> &'a [Value] {
    node.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The window Sway shows at `press`: on the pressed output, a fullscreen window first, then the floating ones
/// from the top down, then the tiled one there.
fn sway_window(tree: &Value, press: &Press) -> Option<(u32, String)> {
    let outputs: Vec<&Value> = children(tree, "nodes")
        .iter()
        .filter(|node| {
            node.get("type").and_then(Value::as_str) == Some("output")
                // Sway keeps the windows put away on an output of its own that no screen shows.
                && node.get("name").and_then(Value::as_str) != Some("__i3")
        })
        .collect();
    let output = match &press.output {
        Some(name) => *outputs
            .iter()
            .find(|output| output.get("name").and_then(Value::as_str) == Some(name))?,
        // A desktop too old to name its outputs is understood while it has one.
        None if outputs.len() == 1 => outputs[0],
        None => return None,
    };
    let place = rect(output.get("rect")?)?;
    let (x, y) = (place.x + press.x, place.y + press.y);
    let mut shown = Vec::new();
    for workspace in children(output, "nodes") {
        for floating in children(workspace, "floating_nodes") {
            sway_views(floating, true, true, 0, &mut shown);
        }
        for tiled in children(workspace, "nodes") {
            sway_views(tiled, false, true, 0, &mut shown);
        }
    }
    let at = |view: &&SwayView| view.area.holds(x, y);
    let found = shown
        .iter()
        .find(|view| view.fullscreen)
        // A later floating window is drawn over an earlier one.
        .or_else(|| shown.iter().rev().filter(|view| view.floating).find(at))
        .or_else(|| shown.iter().filter(|view| !view.floating).find(at))?;
    Some((found.pid, found.title.clone()))
}

struct SwayView {
    pid: u32,
    title: String,
    area: Rect,
    floating: bool,
    fullscreen: bool,
}

/// The windows Sway says it shows under `node`. `bar` is whether a window directly under it has a title bar of
/// its own above it: in a tabbed or stacked container the titles are a strip of all its windows instead.
fn sway_views(node: &Value, floating: bool, bar: bool, depth: usize, shown: &mut Vec<SwayView>) {
    if depth > DEPTH {
        return;
    }
    let nested = children(node, "nodes");
    if nested.is_empty() {
        let visible = node.get("visible").and_then(Value::as_bool) == Some(true);
        let (Some(pid), Some(mut area)) = (
            node.get("pid").and_then(process),
            node.get("rect").and_then(rect),
        ) else {
            return;
        };
        if !visible {
            return;
        }
        if bar && let Some(strip) = node.get("deco_rect").and_then(rect) {
            area.y -= strip.height;
            area.height += strip.height;
        }
        shown.push(SwayView {
            pid,
            title: title(node, "name"),
            area,
            floating,
            fullscreen: node.get("fullscreen_mode").and_then(Value::as_i64) == Some(1),
        });
        return;
    }
    let own_bars = !matches!(
        node.get("layout").and_then(Value::as_str),
        Some("tabbed" | "stacked")
    );
    for child in nested {
        sway_views(child, floating, own_bars, depth + 1, shown);
    }
}

/// What tells one Hyprland workspace from another in its answers: its address where the release writes one, its
/// number in an older release. No special workspace shown is an empty address or the number 0.
#[derive(Debug, PartialEq, Eq)]
enum HyprlandWorkspace {
    Address(String),
    Number(i64),
}

fn hyprland_workspace(workspace: &Value) -> Option<HyprlandWorkspace> {
    if let Some(address) = workspace
        .get("address")
        .and_then(Value::as_str)
        .filter(|address| !address.is_empty())
    {
        return Some(HyprlandWorkspace::Address(address.to_owned()));
    }
    workspace
        .get("id")
        .and_then(Value::as_i64)
        .filter(|&number| number != 0)
        .map(HyprlandWorkspace::Number)
}

/// The window Hyprland shows at `press`: among the windows of the workspaces the pressed monitor shows, a
/// fullscreen one first, then the floating ones from the top down, then the tiled one there.
fn hyprland_window(monitors: &Value, clients: &Value, press: &Press) -> Option<(u32, String)> {
    let monitors = monitors.as_array()?;
    let monitor = match &press.output {
        Some(name) => monitors
            .iter()
            .find(|monitor| monitor.get("name").and_then(Value::as_str) == Some(name))?,
        None if monitors.len() == 1 => &monitors[0],
        None => return None,
    };
    let x = monitor.get("x")?.as_f64()? + press.x;
    let y = monitor.get("y")?.as_f64()? + press.y;
    let shown = [
        monitor.get("specialWorkspace").and_then(hyprland_workspace),
        monitor.get("activeWorkspace").and_then(hyprland_workspace),
    ];
    struct View<'a> {
        client: &'a Value,
        special: bool,
        floating: bool,
        fullscreen: bool,
    }
    let views: Vec<View<'_>> = clients
        .as_array()?
        .iter()
        .filter_map(|client| {
            let flag = |key: &str| client.get(key).and_then(Value::as_bool);
            if flag("mapped") != Some(true) || flag("hidden") != Some(false) {
                return None;
            }
            let on = client.get("workspace").and_then(hyprland_workspace)?;
            let special = shown[0].as_ref() == Some(&on);
            if !special && shown[1].as_ref() != Some(&on) {
                return None;
            }
            let pair = |key: &str| {
                let pair = client.get(key)?.as_array()?;
                Some((pair.first()?.as_f64()?, pair.get(1)?.as_f64()?))
            };
            let ((left, top), (width, height)) = (pair("at")?, pair("size")?);
            let area = Rect {
                x: left,
                y: top,
                width,
                height,
            };
            // Written as a number by a current Hyprland and as a flag by an older one.
            let fullscreen = match client.get("fullscreen") {
                Some(Value::Bool(fullscreen)) => *fullscreen,
                Some(other) => other.as_i64().is_some_and(|mode| mode != 0),
                None => false,
            };
            area.holds(x, y).then_some(View {
                client,
                special,
                floating: flag("floating") == Some(true),
                fullscreen,
            })
        })
        .collect();
    // A special workspace is shown over the ordinary one.
    let layer = views.iter().any(|view| view.special);
    let here = || views.iter().filter(move |view| view.special == layer);
    let found = here()
        .find(|view| view.fullscreen)
        // Hyprland lists its windows from the bottom up.
        .or_else(|| here().rfind(|view| view.floating))
        .or_else(|| here().find(|view| !view.floating))?;
    Some((
        found.client.get("pid").and_then(process)?,
        title(found.client, "title"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(output: Option<&str>, x: f64, y: f64) -> Press {
        Press {
            output: output.map(str::to_owned),
            x,
            y,
        }
    }

    fn area(x: i64, y: i64, width: i64, height: i64) -> Value {
        json!({"x": x, "y": y, "width": width, "height": height})
    }

    /// A window as Sway lists it: its area without the title bar, which `deco_rect` measures.
    fn view(name: &str, pid: i64, rect: Value, visible: bool) -> Value {
        json!({
            "type": "con", "name": name, "pid": pid, "rect": rect, "visible": visible,
            "deco_rect": area(0, 0, 400, 27), "fullscreen_mode": 0, "nodes": [], "floating_nodes": [],
        })
    }

    /// Two outputs side by side, as a Sway with one tiled, two floating and one put-away window answers.
    fn sway() -> Value {
        let mut floating_low = view("Low", 31, area(300, 300, 400, 300), true);
        floating_low["type"] = json!("floating_con");
        let mut floating_high = view("High", 32, area(500, 400, 400, 300), true);
        floating_high["type"] = json!("floating_con");
        json!({
            "type": "root", "rect": area(0, 0, 3300, 900),
            "nodes": [
                {"type": "output", "name": "__i3", "rect": area(0, 0, 3300, 900), "nodes": [
                    {"type": "workspace", "name": "__i3_scratch", "nodes": [], "floating_nodes": [
                        view("Put away", 40, area(100, 100, 800, 600), false),
                    ]},
                ]},
                {"type": "output", "name": "DP-1", "rect": area(0, 0, 1700, 900), "nodes": [
                    {"type": "workspace", "name": "1", "layout": "splith", "rect": area(0, 0, 1700, 900),
                     "nodes": [view("Tiled", 30, area(120, 147, 1460, 633), true)],
                     "floating_nodes": [floating_low, floating_high]},
                ]},
                {"type": "output", "name": "DP-2", "rect": area(1700, 0, 1600, 900), "nodes": [
                    {"type": "workspace", "name": "2", "layout": "splith", "rect": area(1700, 0, 1600, 900),
                     "nodes": [
                        {"type": "con", "layout": "tabbed", "rect": area(1700, 27, 1600, 873), "nodes": [
                            view("Tab shown", 50, area(1700, 27, 1600, 873), true),
                            view("Tab behind", 51, area(1700, 27, 1600, 873), false),
                        ], "floating_nodes": []},
                     ],
                     "floating_nodes": []},
                ]},
            ],
        })
    }

    #[test]
    fn sway_names_the_tiled_window_under_the_press_and_its_title_bar() {
        let tree = sway();
        let named = |x, y| sway_window(&tree, &at(Some("DP-1"), x, y));
        assert_eq!(named(1200., 600.), Some((30, "Tiled".into())));
        assert_eq!(
            named(1200., 125.),
            Some((30, "Tiled".into())),
            "its title bar"
        );
        assert_eq!(named(40., 60.), None, "the gap beside every window");
        assert_eq!(named(1200., 100.), None, "above the title bar");
    }

    #[test]
    fn sway_floating_windows_are_over_the_tiled_one_and_the_later_over_the_earlier() {
        let tree = sway();
        let named = |x, y| sway_window(&tree, &at(Some("DP-1"), x, y));
        assert_eq!(named(350., 350.), Some((31, "Low".into())));
        assert_eq!(
            named(600., 500.),
            Some((32, "High".into())),
            "where both are"
        );
        assert_eq!(named(850., 650.), Some((32, "High".into())));
    }

    #[test]
    fn sway_places_are_counted_from_the_pressed_output() {
        let tree = sway();
        assert_eq!(
            sway_window(&tree, &at(Some("DP-2"), 500., 400.)),
            Some((50, "Tab shown".into())),
            "the same place on the first output is another window"
        );
        assert_eq!(sway_window(&tree, &at(Some("DP-3"), 500., 400.)), None);
        assert_eq!(
            sway_window(&tree, &at(None, 500., 400.)),
            None,
            "two outputs and no name: nothing is guessed"
        );
        assert_eq!(
            sway_window(&tree, &at(Some("DP-2"), 500., 10.)),
            None,
            "the strip of tabs belongs to no one window"
        );
    }

    #[test]
    fn sway_never_names_a_window_it_does_not_show() {
        let tree = sway();
        // The put-away window and the tab behind would both hold these places.
        assert_eq!(sway_window(&tree, &at(Some("DP-1"), 110., 110.)), None);
        assert_eq!(
            sway_window(&tree, &at(Some("DP-2"), 800., 800.)).map(|(pid, _)| pid),
            Some(50)
        );
    }

    #[test]
    fn sway_fullscreen_covers_its_output() {
        let mut tree = sway();
        tree["nodes"][1]["nodes"][0]["nodes"][0]["fullscreen_mode"] = json!(1);
        assert_eq!(
            sway_window(&tree, &at(Some("DP-1"), 350., 350.)),
            Some((30, "Tiled".into())),
            "over the floating windows too"
        );
    }

    #[test]
    fn sway_names_the_window_with_the_keyboard_wherever_it_is_and_no_container() {
        let mut tree = sway();
        assert_eq!(sway_focused(&tree, 0), None, "none has it");
        tree["nodes"][1]["nodes"][0]["floating_nodes"][1]["focused"] = json!(true);
        assert_eq!(sway_focused(&tree, 0), Some((32, "High".into())));
        let mut tree = sway();
        tree["nodes"][2]["nodes"][0]["nodes"][0]["nodes"][0]["focused"] = json!(true);
        assert_eq!(sway_focused(&tree, 0), Some((50, "Tab shown".into())));
        // The container of the two tabs has it: no one window is meant.
        let mut tree = sway();
        tree["nodes"][2]["nodes"][0]["nodes"][0]["focused"] = json!(true);
        assert_eq!(sway_focused(&tree, 0), None);
    }

    #[test]
    fn a_sway_answer_of_another_shape_names_nothing() {
        let mut tree = sway();
        tree["nodes"][1]["nodes"][0]["nodes"][0]["pid"] = json!(-5);
        assert_eq!(sway_window(&tree, &at(Some("DP-1"), 1200., 600.)), None);
        tree["nodes"][1]["nodes"][0]["nodes"][0]["pid"] = json!("30");
        assert_eq!(sway_window(&tree, &at(Some("DP-1"), 1200., 600.)), None);
        assert_eq!(sway_window(&json!([1, 2]), &at(None, 1., 1.)), None);
        // Nested far deeper than a desktop builds: given up, not followed.
        let mut deep = view("Deep", 60, area(0, 0, 100, 100), true);
        for _ in 0..200 {
            deep = json!({"type": "con", "layout": "splith", "nodes": [deep]});
        }
        let tree = json!({"nodes": [{"type": "output", "name": "DP-1", "rect": area(0, 0, 100, 100),
            "nodes": [{"type": "workspace", "nodes": [deep], "floating_nodes": []}]}]});
        assert_eq!(sway_window(&tree, &at(Some("DP-1"), 50., 50.)), None);
    }

    fn client(title: &str, pid: i64, workspace: Value, at: [i64; 2], size: [i64; 2]) -> Value {
        json!({
            "mapped": true, "hidden": false, "at": at, "size": size, "workspace": workspace,
            "floating": false, "title": title, "pid": pid, "fullscreen": 0,
        })
    }

    /// One monitor to the right of another, in the shape of a current Hyprland: workspaces by address.
    fn hyprland() -> (Value, Value) {
        let work = |address: &str| json!({"address": address, "type": "normal", "name": "w"});
        let monitors = json!([
            {"id": 0, "name": "DP-1", "x": 0, "y": 0, "activeWorkspace": work("0xa1"),
             "specialWorkspace": {"address": "", "type": "", "name": ""}},
            {"id": 1, "name": "DP-2", "x": 1920, "y": 0, "activeWorkspace": work("0xb1"),
             "specialWorkspace": {"address": "", "type": "", "name": ""}},
        ]);
        let mut low = client("Low", 71, work("0xa1"), [300, 300], [400, 300]);
        low["floating"] = json!(true);
        let mut high = client("High", 72, work("0xa1"), [500, 400], [400, 300]);
        high["floating"] = json!(true);
        let mut grouped = client(
            "Behind in its group",
            73,
            work("0xa1"),
            [0, 0],
            [1920, 1080],
        );
        grouped["hidden"] = json!(true);
        let clients = json!([
            client("Tiled", 70, work("0xa1"), [0, 0], [1920, 1080]),
            grouped,
            low,
            high,
            client("Elsewhere", 74, work("0xa2"), [0, 0], [1920, 1080]),
            client("Second", 75, work("0xb1"), [1920, 0], [1280, 1024]),
        ]);
        (monitors, clients)
    }

    #[test]
    fn hyprland_names_the_window_shown_under_the_press() {
        let (monitors, clients) = hyprland();
        let named = |output, x, y| hyprland_window(&monitors, &clients, &at(Some(output), x, y));
        assert_eq!(named("DP-1", 1500., 900.), Some((70, "Tiled".into())));
        assert_eq!(named("DP-1", 350., 350.), Some((71, "Low".into())));
        assert_eq!(
            named("DP-1", 600., 500.),
            Some((72, "High".into())),
            "listed later, drawn over"
        );
        assert_eq!(named("DP-2", 100., 100.), Some((75, "Second".into())));
        assert_eq!(named("DP-2", 1500., 100.), None, "beside the window");
        assert_eq!(named("DP-3", 100., 100.), None);
    }

    #[test]
    fn hyprland_special_workspace_and_fullscreen_are_over_the_rest() {
        let (mut monitors, mut clients) = hyprland();
        let special = json!({"address": "0xc1", "type": "special", "name": "special:notes"});
        monitors[0]["specialWorkspace"] = special.clone();
        clients
            .as_array_mut()
            .unwrap()
            .push(client("Notes", 80, special, [200, 200], [800, 600]));
        let named = |x, y| hyprland_window(&monitors, &clients, &at(Some("DP-1"), x, y));
        assert_eq!(
            named(600., 500.),
            Some((80, "Notes".into())),
            "over the floating ones"
        );
        assert_eq!(named(1500., 900.), Some((70, "Tiled".into())), "beside it");

        let (monitors, mut clients) = hyprland();
        clients[0]["fullscreen"] = json!(2);
        assert_eq!(
            hyprland_window(&monitors, &clients, &at(Some("DP-1"), 600., 500.)),
            Some((70, "Tiled".into()))
        );
    }

    #[test]
    fn an_older_hyprland_that_numbers_its_workspaces_is_understood() {
        let monitors = json!([{"id": 0, "name": "eDP-1", "x": 0, "y": 0,
            "activeWorkspace": {"id": 3, "name": "3"}, "specialWorkspace": {"id": 0, "name": ""}}]);
        let mut full = client(
            "Shown",
            90,
            json!({"id": 3, "name": "3"}),
            [0, 0],
            [1280, 800],
        );
        full["fullscreen"] = json!(false);
        let clients = json!([
            full,
            client(
                "Other workspace",
                91,
                json!({"id": 4, "name": "4"}),
                [0, 0],
                [1280, 800]
            ),
        ]);
        assert_eq!(
            hyprland_window(&monitors, &clients, &at(None, 10., 10.)),
            Some((90, "Shown".into())),
            "one monitor needs no name"
        );
        // Workspace 0 is how it writes "no special workspace": nothing is on it.
        let stray = json!([client(
            "Stray",
            92,
            json!({"id": 0, "name": ""}),
            [0, 0],
            [1280, 800]
        )]);
        assert_eq!(
            hyprland_window(&monitors, &stray, &at(None, 10., 10.)),
            None
        );
    }

    #[test]
    fn a_hyprland_answer_of_another_shape_names_nothing() {
        let (monitors, mut clients) = hyprland();
        assert_eq!(
            hyprland_window(&json!({}), &clients, &at(Some("DP-1"), 1., 1.)),
            None
        );
        assert_eq!(
            hyprland_window(&monitors, &json!("no"), &at(Some("DP-1"), 1., 1.)),
            None
        );
        clients[0]["pid"] = json!(0);
        assert_eq!(
            hyprland_window(&monitors, &clients, &at(Some("DP-1"), 1500., 900.)),
            None
        );
    }

    #[test]
    fn a_desktop_socket_answers_within_a_size_and_a_time() {
        use std::os::unix::net::UnixListener;
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("desk.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            // A tree, then an answer that claims more than is ever read, then one that is cut short.
            let tree = br#"{"nodes":[]}"#;
            for (length, body) in [
                (tree.len() as u32, &tree[..]),
                (u32::MAX, &b""[..]),
                (64, &b"{"[..]),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut asked = [0; 14];
                stream.read_exact(&mut asked).unwrap();
                assert_eq!(&asked[..6], b"i3-ipc");
                let mut answer = b"i3-ipc".to_vec();
                answer.extend(length.to_ne_bytes());
                answer.extend(4_u32.to_ne_bytes());
                answer.extend(body);
                stream.write_all(&answer).unwrap();
            }
        });
        assert_eq!(sway_tree(&socket), Some(json!({"nodes": []})));
        assert_eq!(sway_tree(&socket), None, "too long to be a tree");
        assert_eq!(sway_tree(&socket), None, "shorter than it said");
        server.join().unwrap();
        assert_eq!(sway_tree(&directory.path().join("absent.sock")), None);
    }
}
