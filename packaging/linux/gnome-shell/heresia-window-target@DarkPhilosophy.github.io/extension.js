// The picker Heresia asks for on a GNOME desktop: the screen becomes a target, the window under the pointer is marked
// and the one that is pressed is named by its process. Nothing is changed; the window and its process are left alone.
//
// The protocol is Heresia's (crates/heresia-core/src/window_target.rs): the session-bus name below and three methods.
// `Pick(s purpose) -> (u pid, s title)` answers with one of two errors, `…Error.Cancelled` and `…Error.NotAWindow`,
// when no window is named. `Current() -> (u pid, s title)` names the window that has the keyboard, or answers with the
// second error. `Place() -> (iiii a(iiii))` tells a program where its own window stands and what places lie over it.
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const NAME = 'io.github.DarkPhilosophy.Heresia.WindowTarget';
const PATH = '/io/github/DarkPhilosophy/Heresia/WindowTarget';
const INTERFACE = `
<node>
  <interface name="${NAME}">
    <method name="Pick">
      <arg type="s" direction="in" name="purpose"/>
      <arg type="u" direction="out" name="pid"/>
      <arg type="s" direction="out" name="title"/>
    </method>
    <method name="Current">
      <arg type="u" direction="out" name="pid"/>
      <arg type="s" direction="out" name="title"/>
    </method>
    <method name="Place">
      <arg type="i" direction="out" name="x"/>
      <arg type="i" direction="out" name="y"/>
      <arg type="i" direction="out" name="width"/>
      <arg type="i" direction="out" name="height"/>
      <arg type="a(iiii)" direction="out" name="over"/>
    </method>
  </interface>
</node>`;
// As long as Heresia waits for the person.
const LIMIT_SECONDS = 30;
const PRIMARY = 1;
// How the window under the pointer is marked: what the press would do is told by the colour.
const MARKS = {identify: '53, 132, 228', end: '224, 27, 36'};

export default class WindowTarget {
    enable() {
        this._exported = Gio.DBusExportedObject.wrapJSObject(INTERFACE, this);
        this._exported.export(Gio.DBus.session, PATH);
        this._owner = Gio.bus_own_name_on_connection(
            Gio.DBus.session, NAME, Gio.BusNameOwnerFlags.NONE, null, null);
    }

    disable() {
        this._finish(null, 'Cancelled', 'The picker was switched off');
        if (this._owner) {
            Gio.bus_unown_name(this._owner);
            this._owner = 0;
        }
        this._exported?.unexport();
        this._exported = null;
    }

    // One pick at a time: the screen is one target.
    PickAsync([purpose], invocation) {
        if (this._pick) {
            invocation.return_dbus_error(`${NAME}.Error.Cancelled`, 'A window is already being picked');
            return;
        }
        const cover = new Clutter.Actor({
            reactive: true,
            x: 0,
            y: 0,
            width: global.stage.width,
            height: global.stage.height,
        });
        cover.set_cursor_type(Clutter.CursorType.CROSSHAIR);
        const mark = this._mark(MARKS[purpose] ?? MARKS.identify);
        cover.add_child(mark);
        Main.layoutManager.addTopChrome(cover);
        let grab;
        try {
            grab = Main.pushModal(cover);
        } catch (error) {
            Main.layoutManager.removeChrome(cover);
            cover.destroy();
            invocation.return_dbus_error(`${NAME}.Error.Cancelled`, 'The screen is held by something else');
            return;
        }
        this._pick = {invocation, cover, grab, mark, pressed: null};
        this._pick.timeout = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, LIMIT_SECONDS, () => {
            this._pick.timeout = 0;
            this._finish(null, 'Cancelled', 'No window was pressed');
            return GLib.SOURCE_REMOVE;
        });
        cover.connect('motion-event', (_actor, event) => {
            this._markAt(...event.get_coords());
            return Clutter.EVENT_PROPAGATE;
        });
        this._markAt(...global.get_pointer());
        cover.connect('button-press-event', (_actor, event) => {
            this._pick.pressed = event.get_button();
            return Clutter.EVENT_STOP;
        });
        // The release ends it, so that it never reaches the window that was pressed.
        cover.connect('button-release-event', (_actor, event) => {
            if (this._pick.pressed !== event.get_button())
                return Clutter.EVENT_STOP;
            if (event.get_button() !== PRIMARY) {
                this._finish(null, 'Cancelled', 'The person gave up');
                return Clutter.EVENT_STOP;
            }
            const [x, y] = event.get_coords();
            const window = this._windowAt(x, y);
            if (window)
                this._finish(window);
            else
                this._finish(null, 'NotAWindow', 'That is not a window of a program');
            return Clutter.EVENT_STOP;
        });
        cover.connect('key-press-event', (_actor, event) => {
            if (event.get_key_symbol() === Clutter.KEY_Escape)
                this._finish(null, 'Cancelled', 'The person gave up');
            return Clutter.EVENT_STOP;
        });
    }

    // The mark over the window under the pointer: its edge, and the name of its program.
    _mark(color) {
        const mark = new St.Widget({
            layout_manager: new Clutter.BinLayout(),
            style: `border: 3px solid rgb(${color}); border-radius: 12px; background-color: rgba(${color}, 0.18);`,
            visible: false,
        });
        mark.add_child(new St.Label({
            style: `background-color: rgb(${color}); color: white; font-weight: bold; padding: 6px 12px; border-radius: 9px;`,
            x_align: Clutter.ActorAlign.CENTER,
            y_align: Clutter.ActorAlign.CENTER,
        }));
        return mark;
    }

    _markAt(x, y) {
        const {mark} = this._pick;
        const window = this._windowAt(x, y);
        mark.visible = window !== null;
        if (!window)
            return;
        const frame = window.get_frame_rect();
        mark.set_position(frame.x, frame.y);
        mark.set_size(frame.width, frame.height);
        // A window of a program the desktop has no entry for is called by its title.
        const program = Shell.WindowTracker.get_default().get_window_app(window);
        const name = program && !program.is_window_backed() ? program.get_name() : null;
        mark.get_first_child().text = name ?? window.get_title() ?? window.get_wm_class() ?? '';
    }

    // The window the person works in.
    CurrentAsync(_parameters, invocation) {
        const window = global.display.focus_window;
        if (window && window.get_pid() > 0)
            invocation.return_value(new GLib.Variant('(us)', [window.get_pid(), window.get_title() ?? '']));
        else
            invocation.return_dbus_error(`${NAME}.Error.NotAWindow`, 'No window of a program has the keyboard');
    }

    // Where the window of the program that asks stands: a Wayland window is not told that by the desktop. The windows
    // over it are given by their places alone; the ones no window manager manages (menus, tips) are not among them.
    PlaceAsync(_parameters, invocation) {
        Gio.DBus.session.call(
            'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus', 'GetConnectionUnixProcessID',
            new GLib.Variant('(s)', [invocation.get_sender()]), new GLib.VariantType('(u)'),
            Gio.DBusCallFlags.NONE, -1, null, (bus, result) => {
                let pid = 0;
                try {
                    [pid] = bus.call_finish(result).deepUnpack();
                } catch (_error) {
                    // It left the bus: it has no window here to name.
                }
                // The lowest first.
                const windows = global.get_window_actors().map(actor => actor.meta_window);
                const at = windows.findIndex(one => pid > 0 && one?.get_pid() === pid &&
                    one.get_window_type() === Meta.WindowType.NORMAL && !one.minimized);
                if (at < 0) {
                    invocation.return_dbus_error(`${NAME}.Error.NotAWindow`, 'That program shows no window');
                    return;
                }
                const place = window => {
                    const {x, y, width, height} = window.get_frame_rect();
                    return [x, y, width, height];
                };
                const over = global.get_window_actors().slice(at + 1)
                    .filter(actor => this._isShown(actor) && actor.meta_window.get_pid() !== pid &&
                        !actor.meta_window.is_override_redirect())
                    .map(actor => place(actor.meta_window));
                invocation.return_value(new GLib.Variant('(iiiia(iiii))', [...place(windows[at]), over]));
            });
    }

    // Whether a window is on the screen, on the workspace shown. The desktop's own background is not one.
    _isShown(actor) {
        const window = actor.meta_window;
        return window && actor.visible && !window.minimized &&
            window.get_window_type() !== Meta.WindowType.DESKTOP && window.showing_on_its_workspace() &&
            window.located_on_workspace(global.workspace_manager.get_active_workspace());
    }

    // The topmost window of a program under a point of the screen, on the workspace shown.
    _windowAt(x, y) {
        const actors = global.get_window_actors();
        for (let index = actors.length - 1; index >= 0; index--) {
            if (!this._isShown(actors[index]))
                continue;
            const window = actors[index].meta_window;
            const frame = window.get_frame_rect();
            if (x >= frame.x && x < frame.x + frame.width && y >= frame.y && y < frame.y + frame.height)
                return window.get_pid() > 0 ? window : null;
        }
        return null;
    }

    _finish(window, error, message) {
        const pick = this._pick;
        if (!pick)
            return;
        this._pick = null;
        if (pick.timeout)
            GLib.source_remove(pick.timeout);
        try {
            Main.popModal(pick.grab);
        } catch (_error) {
            // The grab was already let go with the actor.
        }
        Main.layoutManager.removeChrome(pick.cover);
        pick.cover.destroy();
        if (window) {
            const title = window.get_title() ?? '';
            pick.invocation.return_value(new GLib.Variant('(us)', [window.get_pid(), title]));
        } else {
            pick.invocation.return_dbus_error(`${NAME}.Error.${error}`, message);
        }
    }
}
