# Window layout

A Heresia window is `window { bar, page { panel, … }, page { panel, … } }`: **one bar and pages, and a page is made of panels**. Windows of their own can stand beside it, attached to its sides, see [Attached windows](#attached-windows). This is the vocabulary of [`heresia_api::layout`](../../crates/heresia-api/src/layout.rs); the host draws the window from it and extensions name its parts with it.

## The bar

The bar is the header: navigation, search, the actions and the window controls, and the quick graphs when there is room for them inside it. It belongs to the window directly and has no border. Nothing else belongs to the window directly.

## Pages

A page is what the navigation chooses: Performance, Apps, Services and Containers, then the pages extensions add (placement `workspace`, which needs the `workspace` grant and a native Settings choice). The window shows one page at a time. A page has no border of its own: it is the room its panels share.

## Panels

A page is made of panels, each drawn inside a fine border of its own, with the room between panels set in Settings → Display (`panel_gap`, from 0 to 24; at 0 the panels touch and the borders read as lines; a panel with an edge that resizes it keeps the 8-point handle of that edge between it and its neighbour). A panel is attached to the left or the right of the page's main panel, or lies over the middle of the window (`overlay`).

| Panel | Pages | Attached | Default | Zones | Extension adds with |
| --- | --- | --- | --- | --- | --- |
| `main` | every page | none | none | none | `workspace` |
| `hardware` | every page | left | left | none | `device-card` |
| `properties` | apps, services, containers | overlay, left, right | overlay | none | `inspector-tab` |
| `graphs` | every page | none | none | top, bottom | nothing |
| `extension` | every page | left, right | left | none | `side-panel` |

- **Main** is the page's content: the process list, the services, the containers, the performance graphs. Every page has one and it fills what the others leave. An extension's page draws its own surface on a canvas (`hosted-page` and `canvas`), so a program such as a web browser can be a page of the window, listed after the built-in ones. An extension's side panel can hold a canvas the same way, and is drawn beside the page while the page itself is drawn: each has its own mount.
- **Hardware** is the hardware selector: the devices, each with its graph, beside the page. It is open on Performance and can be opened beside the other pages. An extension adds a device card to it with `device-card`.
- **Properties** is the panel of the selected process, service or container. It lies over the middle until the person attaches it to the left or the right of the list, and it is embedded in the page it belongs to, which makes room for it. An extension adds a tab to it with `inspector-tab`.
- **Graphs** is the graph panel: pinned measurements as cards, above and below what the page shows, in every page. It is a panel of the page and never a window, and the page makes room for it: its top zone is the first panel of the page's column and its bottom zone the last, each as wide as the column (what the panels at the sides leave) and as tall as its own cards, so the bottom zone lies above the bar when the bar is at the bottom and the top zone below it when the bar is at the top. A graph let go anywhere over the upper or the lower half of the page goes there, and back over the bar it is one of the quick graphs again, see [Where a graph goes](#where-a-graph-goes).
- **Extension** panels are the ones an extension adds at the left or the right of one or more pages (`side-panel`, the `side` of the item, `views` naming the pages it applies to; empty means all). The host reports where it shows the panel. A panel of an extension is attached `left` or `right`; the host refuses `overlay` for it.

## Sizes and positions

Nothing is placed at a fixed number: the page lays its panels out from its edges inward, in the order they are attached, and gives the main panel what is left. A panel that can be resized has a handle on its edge toward the page: the hardware selector and the properties (their widths), an extension's panel (its width, kept for each panel, from 144 to 600 points) and the graph panel (the height of its cards, from 56 to 240 points, pulled from the edge of a zone). The sizes are kept in the settings and are taken as the nearest value there can be when read from a file.

## Attached windows

An attached window is a window of its own that stands **outside** the Heresia window, against one of its sides (`Side`, `Attached`), and moves with it: `window : attached window`, side by side, never one over the other. It has its own size: a window of 120 by 120 points adds 120 by 120 points beside the side it is attached to, not a strip as long as the side. `offset` says how far along the side it stands, and it slides along the side without leaving it. The corners it has against the window are square and the others rounded, so that the two read as one.

| Side | Runs along | The offset is counted from |
| --- | --- | --- |
| `top` | the width | the left edge |
| `bottom` | the width | the left edge |
| `left` | the height | the top edge |
| `right` | the height | the top edge |

- `Host` is the window others are attached to: its area, and how far its rounded corners reach along its sides. An attached window stands on the straight part between them.
- `Attached::place(host, size)` is where a window of `size` stands: flush against its side, `offset` along it. A window longer than the side starts where the side does.
- `Attached::nearest(host, size, point)` is how a window carried so that its middle is at `point` is attached: to the side the point is furthest out of, slid to where the point is along it. `Attached::to` is the same for a side already chosen.
- `Attached::clear(host, size, taken)` slides it the least it takes to stand clear of the windows already attached, with `ATTACHED_GAP` between them.
- `ATTACHED_REACH` is how far outside the window something can be let go and still be attached to it.

The desktop shows an attached window, and it needs one that can. Wayland can, through the engine's satellites; X11, Windows and macOS do not yet, and there a widget the person attached is a window of the desktop's own where one can stand. A window that fills the screen has no room beside it: what is attached to it is not shown until it is restored. Nothing is drawn over the page instead, in any of these cases.

The graph widget is the first attached window: a stack of the cards of the graphs the person took out of the window. The widgets of one side arrange themselves in the order of their offsets; along the top and the bottom they grow narrower together when they do not fit, and one that still has no room stands on another side while the window is that small. What the person chose stays saved.

An extension offers windows of its own with the placement `attached-window` and the capability of the same name: an item with its `width` and `height` and, if it likes, the side it first stands against ([manifests](manifests.md#items-and-elements)). It is off until the person chooses it under **Beside the window** in the menu of a navigation tab; from then on it is where they leave it (`attached_windows` in the settings), its strip slides it along the sides, and its cross takes it away. The host draws its elements as in a side panel and tells the extension where it stands (`attached-window`). It is never put into the page, into a stack of graphs or over the other windows.

## Where a graph goes

A graph is carried by its tile, by its card or, with the whole widget, by the strip at the widget's top. What it becomes is where it is let go, and that is already shown while it is carried:

| Let go | It is | Shown while carried |
| --- | --- | --- |
| over the bar | a tile of the bar | the other tiles make room |
| over the upper half of the page | a card in the top zone of the graph panel | the page makes room above its main panel and the graph is there |
| over the lower half of the page | a card in the bottom zone of the graph panel | the page makes room below its main panel and the graph is there |
| outside, within reach of a side | a widget attached to that side | the widget stands there |
| over a widget | a card at the end of its stack | the stack is longer by it |
| further out | a widget over the other windows, where one can stand | a word at the window's side |

Escape puts it back where it was.

## What is not part of the window

The widget over the other windows is a window of the desktop's own and not part of this one. A status segment, a process column and a menu entry belong to the bar or to a table, not to a panel; an extension adds them with their own placements.

## Words

`Attachment` is `left`, `right` or `overlay`; `Zone` is `top` or `bottom`; `Side`, for an attached window, is `top`, `bottom`, `left` or `right`. The `side` of an item and the `side` of a reported placement are an `Attachment`.
