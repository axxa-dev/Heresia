"""Test-only local API fixture. It is never bundled or imported by the application."""
import copy
from http.server import BaseHTTPRequestHandler
import json
from pathlib import Path
import re
import socketserver
import threading
import urllib.parse

RUNNING = "a" * 64
STOPPED = "b" * 64


class EngineFixture:
    def __init__(self, endpoint, *, empty=False):
        self.endpoint = str(endpoint)
        self.events = []
        self.failures = {}
        self.lock = threading.Lock()
        self.rows = {} if empty else {
            RUNNING: {"Id": RUNNING, "Names": ["/fixture-running"], "Image": "fixture:local", "State": "running", "Status": "Running", "Command": "never export command arguments", "Labels": {"private": "never export labels"}},
            STOPPED: {"Id": STOPPED, "Names": ["/fixture-stopped"], "Image": "fixture:local", "State": "exited", "Status": "Exited"},
        }
        self.stats = {
            "cpu_stats": {"cpu_usage": {"total_usage": 200}, "system_cpu_usage": 1000, "online_cpus": 8},
            "precpu_stats": {"cpu_usage": {"total_usage": 100}, "system_cpu_usage": 500},
            "memory_stats": {"usage": 32 * 1024 * 1024, "limit": 128 * 1024 * 1024},
            "networks": {"eth0": {"rx_bytes": 1000, "tx_bytes": 2000}},
            "blkio_stats": {"io_service_bytes_recursive": [{"op": "Read", "value": 4096}, {"op": "Write", "value": 8192}]},
        }
        self.top = {"Titles": ["PID", "PPID", "COMMAND"], "Processes": [["17", "1", "fixture-worker"], ["1", "0", "fixture-init"]]}
        self.pid_mode = ""
        self.network_mode = "bridge"
        fixture = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def setup(self):
                super().setup()
                self.connection.settimeout(2)

            def log_message(self, *_):
                pass

            def reply(self, status, data=None):
                body = json.dumps(data).encode() if data is not None else b""
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                if body:
                    try:
                        self.wfile.write(body)
                    except (BrokenPipeError, ConnectionResetError):
                        # Error bodies are deliberately discarded by the client.
                        pass
                self.close_connection = True

            def do_GET(self):
                parsed = urllib.parse.urlsplit(self.path)
                path = re.sub(r"^/v1\.[0-9]+", "", parsed.path)
                with fixture.lock:
                    fixture.events.append(("GET", self.path))
                    if path in fixture.failures:
                        return self.reply(fixture.failures[path], {"message": "private engine diagnostic must not escape"})
                    if path == "/version":
                        return self.reply(200, {"ApiVersion": "1.43", "MinAPIVersion": "1.24"})
                    if path == "/containers/json":
                        return self.reply(200, list(fixture.rows.values()))
                    inspection = re.fullmatch(r"/containers/([a-f0-9]{64})/json", path)
                    if inspection and inspection[1] in fixture.rows:
                        return self.reply(200, {"Id": inspection[1],
                                               "HostConfig": {"PidMode": fixture.pid_mode, "NetworkMode": fixture.network_mode},
                                               "Config": {"Env": ["never export fixture environment"]}})
                    match = re.fullmatch(r"/containers/([a-f0-9]{64})/(stats|top)", path)
                    if not match or match[1] not in fixture.rows:
                        return self.reply(404, {"message": "missing fixture"})
                    if match[2] == "stats":
                        return self.reply(200, copy.deepcopy(fixture.stats))
                    if urllib.parse.parse_qs(parsed.query).get("ps_args") != ["-eo pid,ppid,comm"]:
                        return self.reply(400, {"message": "must not request command arguments"})
                    return self.reply(200, copy.deepcopy(fixture.top))

            def do_POST(self):
                path = re.sub(r"^/v1\.[0-9]+", "", urllib.parse.urlsplit(self.path).path)
                with fixture.lock:
                    fixture.events.append(("POST", self.path))
                    if path in fixture.failures:
                        return self.reply(fixture.failures[path], {"message": "private engine diagnostic must not escape"})
                    match = re.fullmatch(r"/containers/([a-f0-9]{64})/(start|stop|restart)", path)
                    if not match or match[1] not in fixture.rows:
                        return self.reply(404, {"message": "missing fixture"})
                    fixture.rows[match[1]]["State"] = "exited" if match[2] == "stop" else "running"
                    fixture.rows[match[1]]["Status"] = fixture.rows[match[1]]["State"]
                    return self.reply(204)

        class Server(socketserver.ThreadingMixIn, socketserver.UnixStreamServer):
            daemon_threads = False
            block_on_close = True

        self.server = Server(self.endpoint, Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.02})
        self.thread.start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=3)
        if self.thread.is_alive():
            raise RuntimeError("fixture server did not stop")
        Path(self.endpoint).unlink(missing_ok=True)
