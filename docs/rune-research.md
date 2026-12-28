# Rune research notes for Bifrost (v2ray/Xray client UI)

Pinned Rune rev: `146052408d01d631e93a67dfcd00de40037fb40b`.
Sources read (authoritative): `/home/ronin/.cargo/git/checkouts/rune-c9b805e9ed8a3730/1460524`.
**All paths below are relative to that Rune checkout root** unless prefixed `ezdlr:`.
Working reference app on the same rev: `/home/ronin/Projects/ezdlr-rune` (`crates/ezdlr/src/main.rs`,
`Cargo.toml`). Newer compiler patterns matter: edition 2024, let-chains used in the examples.

Cargo deps (same pattern as ezdlr `Cargo.toml:24-25`; no `[patch.crates-io]`):

```toml
rune = { git = "https://github.com/anomalyco/rune", rev = "146052408d01d631e93a67dfcd00de40037fb40b" }
rune-kit = { git = "https://github.com/anomalyco/rune", rev = "146052408d01d631e93a67dfcd00de40037fb40b" }
# optional, same rev: rune-theme-opencode (icons + Inter/IBM Plex fonts), rune-notify (tray/toasts)
```

Feature notes: `rune` default features include `json`, `devtools`, `headless`, `desktop-shell`, `dbus`.
`--snap/--tree/--script/--theme` work in **debug** builds via `all(debug_assertions, feature="devtools")`;
**release** builds need `features = ["tooling"]` (`crates/rune/src/tooling.rs:462-464`). Native file
dialogs need `features = ["native-file-dialog"]`. `rune-kit` defaults = `["syntax","studio"]`;
`studio` bundles `chart` (LineChart), `code-editor`, etc. (`crates/rune-kit/Cargo.toml`).
For lean builds use `rune-kit = { ..., default-features = false, features = ["chart"] }` if needed.

---

## 1. Bootstrap, hooks, wake, headless tooling

`AppSpec<S>` fields (all public, exact names, `crates/rune/src/tooling.rs:18-60`):
`title: &'static str`, `size: (f32,f32)`, `min_size: Option<(f32,f32)>` (default 420x400),
`init: fn() -> S`, `view: fn(&S, &mut Cx<S>) -> El`, `scenes: &'static [(&'static str, fn(&mut S))]`,
`fonts: &'static [&'static [u8]]` (empty keeps built-in Inter), `families: (&'static str,&'static str)`
(default `("Inter","ui-monospace")`), `setup: Option<fn(&mut S, Waker)>`,
`poll: Option<fn(&mut S, f64, &mut Tx) -> bool>` (seconds since start, virtual headless; return `true`
only when visible state changed), `on_key: Option<fn(&mut S, &KeyEvent, &mut Tx) -> bool>` (true consumes).
Helper: `AppSpec::new(title, size, init, view)` and struct-update `..AppSpec::new(..)`.

```rust
fn main() {
    rune::set_app_id("dev.bifrost.app");
    let headless = rune::is_headless();
    if !headless && !rune::single_instance("dev.bifrost.app") { return; } // free fn, before the window
    let app = rune::App::new(rune::AppSpec {
        setup: Some(setup), poll: Some(poll), min_size: Some((900.0, 600.0)), on_key: Some(on_key), scenes: SCENES,
        ..rune::AppSpec::new("Bifrost", (1240.0, 800.0), State::new, view)
    })
    .on_open_url(|s: &mut State, url: &str, _tx: &mut rune::Tx| { /* vless://... import */ });
    let handle = app.handle(); // AppHandle<State>: Clone+Send+Sync; update(|s, tx|..), wake(), quit(), set_color_scheme(..)
    app.on_ready(move |_window| { /* after frame 1; skipped in headless (hooks.rs ~721) */ })
       .on_close(|s: &mut State, _tx: &mut rune::Tx| { /* persist */ })
       .run(); // or .try_run() -> Result<(), String>; .keep_running() keeps event loop after close
}
```
- `Waker` is `pub type Waker = Arc<dyn Fn() + Send + Sync>` (`crates/rune-core/src/lib.rs:157`). `AppSpec::setup`
  runs once at startup, headless too (`tooling.rs:306-336`). Clone the waker into the background engine and call
  `waker()` when a snapshot changed; `poll` (start of every frame, before input) then runs and `true` recommits
  (ezdlr `crates/ezdlr/src/main.rs:498-509`). `tx.wake_after(Duration)` schedules a poll (unscaled; `ZERO` from
  poll = next frame); also `tx.wake_at(secs)` (frame clock), `tx.wake_after_key(key, d)`, `tx.request_poll()`
  (needed from `live_only` handlers), `tx.instant()`/`tx.settle()` (no animation), `tx.animated()`, `tx.live_only()`
  (`crates/rune/src/el/tx.rs:360,391,519,564,632,677`).

```rust
fn setup(s: &mut State, wake: rune::Waker) { s.engine.set_waker(move || wake()); }
fn poll(s: &mut State, _clock: f64, tx: &mut rune::Tx) -> bool {
    let changed = s.engine.poll_snapshot_into(&mut s.snapshot); // revision compare only; no I/O on UI thread
    if s.connecting || s.snapshot.traffic_live() { tx.wake_after(std::time::Duration::from_millis(100)); }
    changed // false = no view rebuild
}
```
- Runtime theme switch: keep `theme_pref: ThemePref {System, Light, Dark}` in state, resolve
  `let dark = pref.resolve(cx.system_dark());` and pick the `Kit` for it (ezdlr `kit(dark)`, `main.rs:888-908`).
- Headless flags (`crates/rune/src/tooling/flags.rs`, `args.rs`): `--scene NAME` applies `AppSpec.scenes` to initial
  state (`tooling.rs:661-700`); Rune **consumes** `--scene`, so detect a demo scene in `init()` via
  `std::env::args()` (ezdlr `demo_requested()`, `main.rs:712-717`) to avoid touching real engine/data; `--list-scenes`
  lists names. `--snap out.png [--at 0.5] [--size 1240x800] [--scale 2] [--theme dark|light] [--settle]` (headless
  default dark); `--tree tree.json` (also `--tree-at T1,T2`); `--script steps.json` replays input over virtual time.
- `--script` format (`tooling/events.rs:403-408`, `tooling/script.rs:26-551`): top-level **array** or
  `{"events":[...]}`. Event fields: `t` seconds (default 0, events sorted), optional `window`, `hold` (tap seconds,
  default 0.08), and `"key":"elementKey"` or `"x":..,"y":..`. `type`: default/`tap`/`click`, `type` (types `"text"`
  into the focused field — focus first by tapping a keyed input or `focus_key`), `key`/`key-up` (`"name":"Escape"|
  "Enter"|"Tab"|"Down"|"Up"|"Left"|"Right"|"a"`, modifiers `"cmd":true|"shift":true|"ctrl":true|"alt":true`; script
  names in `input/key_table.rs:104-117`), `move`, `down`, `up`, `double-click`, `secondary-click`, `drag` (`to` key
  or `dx`,`dy`), `scroll` (`dy`,`dur`), `wheel`, `paste`, `clipboard`, `focus_key` (with `ring`), `file-dialog`
  (`path`), `file-dialog-cancel`, `mark` (`name`), `menu-pick` (`id`), `resize`.

```json
[{"t":0.0,"type":"tap","key":"add-subscription"},
 {"t":0.2,"type":"type","key":"sub-url","text":"https://example.com/sub"},
 {"t":0.4,"type":"tap","key":"sub-save"}, {"t":0.6,"type":"key","name":"Escape"}]
```
  Run: `cargo run -p bifrost -- --scene demo --theme dark --size 1240x800 --snap /tmp/b.png --settle`
  and `... --script /tmp/steps.json --tree /tmp/tree.json --snap /tmp/after.png`.

## 2. App shell: SplitView, Sidebar, Toolbar, Page

`rune_kit::shell` (also re-exported at `rune_kit::*`) exports `SplitView`, `Sidebar`, `SidebarSection`,
`SidebarHeader`, `SidebarRow`, `RowStatus`, `SidebarToggle`, `Toolbar`, `Page`, `PaneState`, `PaneMotion`,
`SidebarPeek`, `SplitPane`, `MasterDetail`, `TabStrip` (`crates/rune-kit-core/src/shell/mod.rs`).
Canonical compiled example: `crates/rune-kit/examples/shell.rs` (read lines 1-348), stories:
`examples/kit-gallery/src/stories/sidebar.rs`, `split_view.rs`.

```rust
use rune_kit::shell::{PaneMotion, PaneState, Sidebar, SidebarRow, SidebarSection, SidebarToggle, SplitView, Toolbar};
// State: sidebar: PaneState::new(248.0).range(180.0, 420.0), inspector: PaneState::new(300.0).range(240.0, 460.0).collapsed()
let sidebar_el = Sidebar::new().label("Navigation").inset(10.0).row_gap(2.0)
    .header(brand_and_add_button)                    // fixed above the scroll list
    .section(SidebarSection::new("Library").rows(library_rows))   // rows: SidebarRow::new(..)..build(&k).key(..)
    .section(SidebarSection::new("Subscriptions").count(groups.len()).action(add_icon_btn)
        .rows(groups.iter().map(|g| SidebarRow::new(g.name.clone()).icon(&ic::GLOBE)
            .badge(g.count.to_string()).selected(s.active_group == Some(g.id))
            .on_select({ let id = g.id; move |s: &mut State, _tx| s.active_group = Some(id) })
            .build(&k).key(format!("group-{}", g.id)))))
    .footer(SidebarRow::new("Settings").icon(&ic::SETTINGS).height(32.0)
        .on_select(|s: &mut State, _tx| s.settings_open = true).build(&k).key("open-settings"))
    .build(&k);
let toolbar = Toolbar::new().title("All servers").trailing(/* search, connect button, IconButtons */);
let shell = SplitView::new(main_pane)                // main is any El filling the pane
    .sidebar(&s.sidebar, |s: &mut State| &mut s.sidebar, sidebar_el)
    .inspector(&s.inspector, |s: &mut State| &mut s.inspector, inspector_el)
    .toolbar(toolbar).titlebar_inset(cx.titlebar_inset())   // clears macOS traffic lights
    .flat_main(true).toolbar_in_panel().sidebar_toggle(SidebarToggle::new().in_header())
    .main_min_width(620.0)                           // auto-suppresses inspector then sidebar when narrow
    .on_inspector_width_change(|s: &mut State, w: f32| s.inspector_w = w)
    .build(&k);
```

- `Sidebar` builders (`shell/sidebar.rs:66-136`): `.label`, `.inset(points)` (default 8),
  `.header_gap`, `.header_padding(top,bottom)`, `.row_gap`, `.row_height(points)`, `.header(El)`
  (push), `.footer(El)` (push — rendered **outside** the scroll list at the bottom, `:166-168`),
  `.section(SidebarSection)`, `.child(El)`, `.virtual_rows(count, key, build)` (needs `.row_height` and
  matching `SidebarRow::height`), `.body(El)` (custom self-scrolling body; excludes list semantics).
- `SidebarRow::new(label)` (`shell/sidebar.rs:377-715`): `.icon(&'static Icon)`, `.avatar(El)` (16pt lead
  instead of icon), `.subtitle(String)` (two-line, default height 40), `.detail(String)` (faint trailing
  text, e.g. `"42 ms"`), `.badge(String)` (trailing pill), `.trailing(El)` (arbitrary trailing element,
  e.g. a latency `Badge`), `.status(RowStatus::{Busy,Attention,Unread,Other(El)})`, `.selected(bool)`,
  `.depth(u8)`, `.height(px)`, `.title_style(TextStyle)`, `.select_only()`, `.on_select(|s, tx|)`,
  `.on_double_click`, `.on_close` (close button appears on hover in status slot), `.renaming(..)`,
  `.reorder(..)`. Selected look is built in: fill `c.pressed`, `text_base`/`icon_base`, hover via
  `k.interactive(row)` (`:572,621-624`). Custom brand row: build your own `row()` with brand gradient +
  `.on_press` and put it in `.header(..)` rather than fighting `SidebarRow` styling.
- `SidebarSection::new(title)` (`:276-324`): `.key`, `.collapsed(bool)`, `.count(usize)` (renders
  "N items" a11y + count), `.action(El)`, `.on_toggle(|s, tx|)`, `.row(El)`, `.rows(iter)`. Header
  sticks to the top while rows scroll (`sticky_top(0.0)`).
- `Toolbar::new()` (`shell/toolbar.rs:34-117`): `.leading(El)`, `.center(El)`, `.title(String)`,
  `.trailing(El)` (push), `.label`, `.material(SystemMaterial)`. Height = 48pt (+text scale), drag region,
  centre title clears both sides and truncates. For a search box in the toolbar, put it in `.leading(..)`
  or `.center(..)` or just skip `Toolbar` and build a 56pt `row()` inside main (ezdlr does the latter).
- `SplitView::new(main)` (`shell/split.rs:203-464`): `.sidebar(&PaneState, accessor, El)`,
  `.inspector(&PaneState, accessor, El)`, `.toolbar(Toolbar)`, `.titlebar(bool)`,
  `.titlebar_inset(pts)`, `.sidebar_toggle(SidebarToggle)`, `.hide_sidebar_toggle()`, `.flat_main(bool)`,
  `.toolbar_in_panel()`, `.frame_inset(pts)`, `.background(Option<Color>)`, `.sidebar_padding(start,end)`,
  `.pane_motion(PaneMotion)`, `.sidebar_peek(SidebarPeek)`, `.reduced_motion(cx.is_reduced_motion())`,
  `.main_min_width(pts)`, `.grip_keys(..)`, `.on_sidebar_width_change{,_tx}(|s, w| ..)`,
  `.on_inspector_width_change{,_tx}`, `.key(..)`. `PaneState::new(width)` + `.range(min,max)` +
  `.collapsed()` + `.toggle()` + `.is_open()` (`shell/pane.rs:91-187`). Persist widths with
  `on_*_width_change` and restore through `PaneState::new(saved)`.
- `Page::new(body).title("Settings").leading(back).trailing(done).titlebar_inset(inset).frame_inset(8.0).toolbar_in_panel().build(&k)`
  is a full-window no-sidebar screen matching SplitView chrome (`shell/split/page.rs`). For Bifrost a
  settings **Dialog** (or `Sheet`) is usually better than swapping to `Page`; use `Page` only if
  settings should be a full screen.
- `split_view.rs` story shows `SplitView::new(main).sidebar(..).inspector(..).toolbar(..).sidebar_toggle(toggle).flat_main(flat).build(k)`.

## 3. Long connection lists (300+ rows)

Two viable approaches; pick based on polish vs effort:

**(a) Plain mapped rows in a scroll column (ezdlr pattern, simplest, fine for ~300–2000 rows).**
`main.rs:1324-1347`: outer `col().key("list").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false })
.scroll_edge_fade(18.0).child(col().w_full().px(20.0).pb(16.0).gap(6.0).children(rows))`. Each row is a fully
custom `El` (ezdlr `download_row`, `:1446-1665`): rounded `col`/`row` with `.key(format!("srv-{id}"))`,
`.role("listitem")`, `.label(name)`, `.description(meta)`, `.hover_border(k.c.border_hover)`, selected
state via `.fill(k.c.layer_02)` + a 2pt accent bar or `.border(1.0, k.c.border_active)`, icon tile, `row` title with `.grow(1.0).min_w(0.0).truncate()`,
latency/protocol `Badge`s, action `Button`s or `IconButton`s. Group headers are just extra `row()`s in the
same column. The whole view rebuilds on every state change (including search typing); 300 rows of this
size is acceptable (ezdlr does it), but debounce search or use approach (b) if you want scrolling to be free.

**(b) `El::virtual_rows` (only visible rows + overscan between `.scroll(..)` and the rows element).**
Verified contract (`crates/rune/src/el/virtual_rows/builders.rs:12-110,216-254`):
- The rows element **must** call `.growth(GrowthSpec::default())` **and** `.virtual_rows(count, est_row_h, key, build)`,
  must sit inside a `.scroll(ScrollSpec{..})` viewport, and must have no other children.
- `key: impl Fn(&S, usize) -> Cow<'_, str>` (use `Cow::Borrowed(id.as_str())` or `format!(..).into()`);
  `build: impl Fn(&S, usize) -> El`. Both capture nothing borrowed. Handlers inside rows **must look up
  the item by key/id, never by index** (a memoized row keeps handlers when rows shift).
- Rows are fixed estimated height (e.g. 64.0); measured heights are remembered by key, but same-height
  rows are what you want. Layout mounts visible + up to a viewport either side, ramping half a viewport
  per frame on jumps.
- Optional: `.virtual_rows_version(hash)` (skips per-row key reconciliation; bump on reorder/filter),
  `.virtual_rows_append_only()` + `.virtual_rows_prefix_version(..)`, `memo(&id, version, || row_el)`
  inside `build` keeps the subtree while the row stays built.
- Unbuilt rows do not exist for a11y/Tab/inspector. `Tx::scroll_into_view(key)` / `scroll_center(key)`
  reach rows by key; selection must be in `S` (or `tx.scroll_into_view`) rather than `El::reveal_selected`.
- Virtual rows can't easily include inline group headers (docs: flatten a header as its own row/key).

```rust
col().key("server-list").scroll(ScrollSpec { stick_bottom: false }).grow(1.0).min_h(0.0).child(
    col().key("rows").growth(GrowthSpec::default()).virtual_rows(
        s.visible.len(), 64.0,
        |s: &State, i| s.visible[i].id.as_str().into(),          // stable key
        |s: &State, i| {
            let id = s.visible[i].id;                             // Copy id; look up by id in handlers
            let srv = &s.servers[id];
            memo(&srv.id, (srv.selected, srv.ping_ms, srv.load), || server_row(s, srv, &s.k))
        },
    ),
)
```
`.virtualize(est_h)` is the non-lazy variant (`children(rows)` still builds every row each commit; debug builds
warn when it builds >200 rows and 4x what mounts). `Table` + `TableState` (`kit-gallery/src/stories/table.rs`)
is the columnar virtualised option (10k rows), but custom rows give better visual polish for server cards.
Sidebar long lists: `Sidebar::row_height(h).virtual_rows(count, key, |s,i| SidebarRow::new(..).height(h)..build(k))`
(`shell.rs:190-196`); `Cow` import from `std::borrow::Cow`.

## 4. rune-kit components at this rev

Every non-overlay builder ends `.build(&k) -> El` (takes `&Kit`; `Rc<Kit>` from `cx.kit()` derefs).
Overlay builders end `.build(&k, &mut layer) -> El` where `layer: Vec<El>` is returned in place of the
trigger; mount overlays at the root with `rune_kit::root(body, layer)` (renders `el().key("kit-root")
.w_full().h_full().child(body.w_full().h_full()).children(overlays)`, `crates/rune-headless/src/lib.rs:632-639`).

| Component | Constructor + verified builders (source) |
|---|---|
| `Button` | `Button::new("Connect").variant(ButtonVariant::Contrast).control_size(ControlSize::Regular).icon(&ic::BOLT).on_press(\|s\| ..).build(k)`. Variants (`controls/actions/skin.rs:6`): `Neutral, Danger, Warning, Outline, Contrast, Submit, Ghost, GhostMuted, GhostFaint, Loading`. Sizes (`lib.rs:473`): `Mini, Small, Regular, Large, ExtraLarge`. Also `.leading(El)`, `.trailing(El)`, `.skin(ButtonSkin::for_variant(&k, v).fill(c).ink(c).icon(c))`, `.pressed(bool)`, `.expanded(bool)`, `.disabled(bool)`, `.help("tip")`, `.shortcut("cmd+c")`, `.rolling("key")` (animated label), `.on_press(|s, tx| ..)`. Brand CTA: `.skin(ButtonSkin::for_variant(&k, ButtonVariant::Contrast).fill(accent).ink(on_accent).icon(on_accent))` or simply override palette accent. |
| `IconButton` | `IconButton::new(&ic::REFRESH).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Small).label("Refresh").help("Refresh").on_press(\|s\| ..).build(k)`. Variants (`controls/actions/icon_button.rs:11`): `Neutral, Danger, GhostDanger, Outline, Contrast, Submit, Ghost, GhostMuted`. Every icon-only button needs `.label(..)` or `.help(..)` (a11y). `.expanded(bool)`/`.pressed(bool)` hold active look. `.size_px(w,h)`, `.side(px)`. |
| `Badge` | `Badge::new("VMess").variant(BadgeVariant::Accent).icon(&ic::SHIELD).build(k)`. `BadgeVariant` (`containers/badge.rs:8`): `Neutral, Accent, Subtle, Warning, Danger, Success`. `.leading(El)` (e.g. status dot), `.trailing(El)`, `.fill/.color/.border_color/.colors(fill,fg,Some(border))`, `.mono()`, `.font(TextStyle)`, `.truncate()`, `.high_contrast()`, `.standard()`. |
| `Divider` | `Divider::horizontal().build(k)` / `Divider::vertical().build(k)` (1pt `c.border_base`; same file `:331`). |
| `Progress` | `Progress::new(Some(frac /*0..=1*/)).label("Quota").show_value().height(6.0).color(k.c.bg_accent).track_color(k.c.layer_02).build(k)`; `Progress::new(None)` = indeterminate; `.value_text("12.4 / 100 GB")` (`feedback.rs:202-265`). `ProgressCircle::new(0.42).size(28.0).thickness(3.0).build(k)`. |
| `Spinner` | `Spinner::new().size(16.0).color(k.c.icon_muted).essential(false).build(k)` (animates itself; `feedback.rs:22-57`). `Loader::new()`, `Skeleton::new().size(w,h)`. |
| `LineChart` | feature `chart` (on by default via rune-kit `studio`): `LineChart::new("traffic").label("Traffic").labels(x_labels).series("Down", down).series_colored("Up", up, k.c.success.fg).range(0.0, peak).height(56.0).line_width(1.5).max_x_labels(0).format(\|v\| format!("{v:.0}")).build(k)` (`crates/rune-kit-core/src/chart/line.rs:51-137`). Fills width; `NAN` leaves a gap; `.hovered(Option<usize>)` + `.on_hover(\|s, idx\| ..)`. Good for speed sparkline if rebuilding is acceptable; for 60Hz updates prefer Live or rebuild on poll. |
| `Switch` | `Switch::new(s.on).label("System proxy").description("..").control_size(ControlSize::Mini).on_toggle(\|s\| s.on = !s.on).build(k)`; `.track_on_color(c)`; `.standard()/.web()/.flat()/.hide_label()` (`controls/switch.rs`). `Checkbox::new(bool).label(..).on_toggle(..).build(k)`. `SegmentedControl::new(&["All","Auto","Manual"], Some(i)).on_pick(\|s, i, _\| ..).build(k)`. |
| `TextInput` | `TextInput::new(&s.sub_url).width(None).placeholder("https://…").label("Subscription URL").leading_icon(&ic::GLOBE).clear_button().invalid(bool).on_edit(\|s: &mut State\| &mut s.sub_url).on_submit(\|s, tx\| ..).on_change(\|s, tx\| ..).build(k)` (`controls/text_input/{input.rs,mod.rs}`; default width 280, `.width(None)` fills parent — wrap in `el().grow(1.0).min_w(0.0)` like ezdlr `:1291-1300`). |
| `TextArea` | `TextArea::new(&s.edit).rows(8).auto_grow(4, 12).max_height(260.0).width(None).scroll_bar(true).return_inserts_newline(true).label("Links").placeholder(..).on_edit(\|s\| &mut s.edit).build(k)` (`controls/text_input/area.rs:65-326`). Default Return is chat-composer submit; set `return_inserts_newline(true)` for multiline link import. For a modal's primary action use an explicit button. |
| `Field` | `Field::new().label("Subscription URL").suffix("Updated daily").error_opt(err).control(TextInput::new(..).width(None).on_edit(..).build(k)).build(k)` (`controls/field.rs`). `Field` gives visible label + helper/error. |
| `Select` | `Select::new("theme", &["System","Light","Dark"]).label("Appearance").current(Some("System")).open(s.theme_open).on_toggle(\|s\| s.theme_open = !s.theme_open).on_close(\|s\| s.theme_open=false).on_choose(\|s, v: &str, _tx\| ..).appearance(SelectAppearance::Field).fill().menu_width(280.0).build(k, &mut layer)` (`overlays/select.rs:147-565`; story `inputs/select.rs`). `Select::grouped(key, &[("Group","Item"),..])`. |
| `Combobox` | `Combobox::new("server-search", &s.combo, &options /*Vec<ComboboxOption>*/, \|s: &mut State\| &mut s.combo).label("Server").on_choose(\|s, id: &str, tx\| ..).build(k, &mut layer)` (`overlays/combobox.rs:465-673`; `ComboboxOption::new(id,label)`, `ComboboxState`). Heavier than `TextInput` + filter; use only if you want searchable dropdown. |
| `Dialog` | `Dialog::new("add-sub", "Add subscription").open(s.sub_open).description("..").width(520.0).fit().body_padded(true).body_scrollable(true).child(body).footer(footer).on_close(\|s: &mut State\| s.sub_open = false).build(k, &mut layer)` (`overlays/dialog.rs:204`, `overlays/dialog/builder.rs`). Builders: `.fit()` (height to content, capped at window minus margin) vs `.height(px)` (fixed; default 368), `.width(px)` (default 480), `.layer_margin(16.0)` (default 16), `.body_padded(bool)`, `.body_scrollable(bool)` (header+footer stay pinned, body scrolls — use for the Settings dialog), `.header(bool)`, `.header_action(El)`, `.header_actions(iter)`, `.footer(El)`, `.click_outside(bool)`, `.close_button(bool)`, `.close_disabled(bool)`, `.close_variant(IconButtonVariant)`, `.on_close`, `.on_key`, `.modal(bool)`. `Dialog::alert(key, title)` exists. |
| `Popover` | `Popover::new("sort-pop").trigger(trigger_el).title("Sort by").description(..).child(content).open(bool).placement(Placement::BottomStart).on_close(\|s\| ..).build(k, &mut layer)` (`overlays/popover_widget.rs:86-652`). `.min_width/.max_width/.width`, `.arrow(bool)`, `.backdrop_blur`, `.surface_fill(Color)`, `.close_on_escape(bool)`, `.on_key`. Lower-level `popover::anchored(&k, content, anchor_key, placement, gap)` and `popover::raised(&k, el, radius)` (`overlays/popover.rs:28,47,79`). |
| `Menu` | `Menu::new("srv-menu").trigger(btn).item(MenuItem::new("Copy link").icon(&ic::COPY).shortcut("mod+c").on_select(\|s\| ..)).separator().item(MenuItem::new("Delete").danger(true).on_select(\|s\| ..)).open(bool).on_close(\|s\| ..).build(k, &mut layer)` (`overlays/menu/mod.rs:57-772`, `menu/item.rs`). `MenuItem::new(label)`: `.key`, `.icon(&Icon)`, `.lead(El)`, `.shortcut("mod+c")`, `.badge(str)`, `.description(str)`, `.help(str)`, `.danger(bool)`, `.checked(bool)`, `.radio(bool)`, `.selected(bool)`, `.enabled(bool)`, `.submenu(Vec<MenuEntry>, open)`, `.on_select(\|s\|)`, `.on_select_tx(\|s, tx\|)`. Context menu: `context_menu(key, trigger_el, Option<PointerPress>)` then `.item(..).build(k, &mut layer)`; store the `PointerPress` from `El::on_secondary_press(\|s, press, tx\| ..)` (story `table.rs:88-120`). |
| `Tooltip` | `Tooltip::new("tip-id").trigger(el).text(&k, "Copy to clipboard").placement(Placement::Top).open(bool).build(k, &mut layer)` (`overlays/overlay.rs:355-581`). Simpler and preferred for plain hover hints: `El::help("text")` on any element (built-in help surface, no layer; `el/help.rs:289`), plus `Button/IconButton::help("..")`. |
| `Toast` | Per-toast `El`: `Toast::new("toast-key", "Subscription updated").description("128 servers").icon(&k, &ic::CHECK).closable().action(&k, "Undo", false, \|s, tx\| ..).on_close(\|s\| s.toast = None).build(&k)`; mount `layer.push(ToastRegion::new().toast(t).build(&k))` (region pinned right 32/bottom 48, 12 gap; `.pin(l,t,r,b)`, `.gap`). (`overlays/toast/mod.rs:61-473`; story `overlays.rs:528-538`). `ToastStack` + `ToastStackState`/`ToastTimer` for queued auto-dismiss toasts (`overlays/toast/stack.rs`). For a transient notice, `ToastRegion` also works per state `Option<Notice>`; ezdlr instead uses an inline `notice_bar` with `.role("alert")`. |
| `Callout` | `Callout::warning().title("No server selected").description("..").icon(&ic::SHIELD).action(btn).closable().on_close(\|s\| ..).build(k)`; constructors `info()/warning()/danger()/success()/neutral()` (`containers/callout.rs`). |
| `Card` | `Card::new().title("Subscription", Some(&ic::GLOBE)).description("..").accent(k.c.bg_accent).action(btn).child(body).build(k)` (`containers/card.rs`). Mostly for dashboard/settings summaries; custom `col().fill(k.c.layer_01).border(1.0,k.c.border_weak).radius(k.radius.lg)` is what ezdlr uses. |
| Others | `SegmentedControl`, `Slider`, `NumberField`, `Keybind`, `CopyButton`, `Link`, `DescriptionList`, `Accordion`, `List`/`ListItem`, `ListRow`, `RollingText`, `HoverCard`, `Sheet` (`overlays/sheet.rs`), `ScrollBar` are exported in `rune-kit-core/src/lib.rs:58-400`. |

Layout primitives (from `rune`): `col()`, `row()`, `el()`, `text(impl Into<String>)` (must own a `String`
or `&'static str`), `spacer()`, `icon(src, size)`, `text_input(&edit, style)`. Common `El` builders:
`.key()`, `.w/.h/.size(w,h)/.w_full()/.h_full()/.w_frac(f)/.grow(1.0)/.shrink()/.shrink_by(0.0)`,
`.min_w(0.0)/.min_h(0.0)/.max_w(px)`, `.padding(px)/.px/.py/.pt/.pb/.pl/.pr/.mx..`, `.gap(px)`,
`.center()/.center_y()/.items_center()/.justify_center()/.justify_end()/.justify_between()`,
`.fill(Color)/.linear_gradient(angle, [(t,color)])/.border(w,color)/.radius(r)`, `.clip_soft(0.0)/
.clip_rounded(r)`, `.absolute(x,y)/.pin(l,t,r,b)`, `.fill(Color::TRANSPARENT)`, `.opacity(f)`,
`.role("button"|"listitem"|"alert"|"status"|"progressbar")`, `.label(str)`, `.description(str)`,
`.focusable(true)`, `.cursor(Cursor::PointingHand)`, hover/press paint `.hover_fill(c)/.hover_border(c)/
.hover(Color::alpha)/.press_fill(c)/.hover_scale(1.02)/.press_scale(0.97)`, rows `.hover_group()` +
children `.group_opacity(0.0,1.0)` (show row actions on hover), `.hover_brightness(1.08)`.
Handlers: `.on_press(|s| ..)`, `.on_press(|s, tx| ..)`, `.on_double_press`, `.on_secondary_press(|s, press, tx| ..)`.

## 5. Theming (light/dark, teal/cyan Bifrost accent)

- `Kit` fields (`crates/rune-kit-core/src/tokens/kit.rs:516-560`): `dark: bool`, `c: Palette`,
  `elevation: Elevation`, `glyph: Glyphs`, `ty: Type`, `radius: Radius`, `motion: Motion`, `metrics`,
  `roles`, `invalid_text`, plus more. `Kit` is `Clone`; components take `&Kit`.
- `Palette` accent-relevant fields (`:25-120`): surfaces `page, bg_base, bg_deep, layer_01..layer_04,
  bg_inverse, bg_contrast, bg_button_neutral, bg_icon_button_contrast`; accent `bg_accent, text_accent,
  icon_accent, border_active, border_focus, submit_fg, submit_icon, submit_highlight, submit_hover`;
  text `text_base, text_muted, text_faint, text_inverse, text_contrast`; icons `icon_base, icon_muted,
  icon_faint, icon_inverse, icon_contrast`; borders `border_muted, border_base, border_strong,
  border_weak, border_hover, border_disabled`; interaction `hover, pressed, contrast_hover,
  contrast_pressed, scrim`; status `success/warning/danger/info: StateColors { bg, fg, border, icon }`
  (`:11-17`); legacy aliases `surface_base, surface_weak, surface_raised, surface_raised_base,
  surface_hover, border_*` etc. `Type` (`:175-205`): `ui` 13/20, `ui_medium`, `ui_compact` 13/16, `small`
  11, `small_medium`, `body` 14/21, `body_medium`, `text_small`, `text_xsmall`, `mono` 12/18
  (`TextStyle::new(12.0,400.0).mono().lh(18.0)`), `caption()` 11/16. `Radius { xs:2, sm:4, md:6, lg:8, xl:10 }`.
- Three ways to build the kit (all verified):
  1. **PaletteSeed (recommended start):** `Kit::from_palette(PaletteSeed { bg, fg, accent })` derives
     layers, contrast-checked muted/faint text, borders, states, elevations; dark is inferred from
     `fg.luminance() > bg.luminance()` (`tokens/palette.rs:97-230`). It sets focus ring **blue** unless
     you call `Kit::from_palette_focus(seed, PaletteFocus::Accent)` (or `.Ink`/`.Custom(c)`). Note
     `border_active` is a neutral lift, so override it to accent if you want accent outlines.
  2. **Neutral + overrides (ezdlr pattern, `main.rs:895-908`):** `Kit::neutral(dark)` then set
     `c.bg_accent/text_accent/icon_accent/border_active/border_focus`. `Kit::neutral` is on
     `tok::theme(dark)` + `tok::accent(0,dark)` blue.
  3. Struct update for forward compatibility: `Kit { c: Palette { ..base.c, bg_accent: teal, .. }, radius: Radius { md: 8.0, ..base.radius }, ..base }`.

```rust
use rune::oklch;
use rune_kit::{Kit, Palette, PaletteFocus, PaletteSeed, Radius};

fn bifrost_kit(dark: bool) -> Kit {
    // dark: cyan-teal on blue-black; light: deep teal on paper. Dark is inferred from fg vs bg luminance.
    let (bg, fg, accent) = if dark {
        (oklch(0.165, 0.018, 225.0), oklch(0.955, 0.006, 210.0), oklch(0.79, 0.125, 193.0))
    } else {
        (oklch(0.985, 0.005, 205.0), oklch(0.235, 0.022, 230.0), oklch(0.565, 0.115, 205.0))
    };
    let base = Kit::from_palette_focus(PaletteSeed { bg, fg, accent }, PaletteFocus::Accent); // accent focus ring
    Kit { c: Palette { border_active: accent, ..base.c }, radius: Radius { md: 8.0, lg: 10.0, xl: 12.0, ..base.radius }, ..base }
}
fn kit(dark: bool) -> &'static Kit { // two OnceLock<Kit> slots (D, L), as in ezdlr
    static D: std::sync::OnceLock<Kit> = std::sync::OnceLock::new();
    static L: std::sync::OnceLock<Kit> = std::sync::OnceLock::new();
    (if dark { &D } else { &L }).get_or_init(|| bifrost_kit(dark))
}
```
  For CTA buttons use `Button::skin(ButtonSkin::for_variant(&k, ButtonVariant::Contrast).fill(k.c.bg_accent).ink(on_accent).icon(on_accent))`
  (or use `ButtonVariant::Submit`, which `from_palette` already solves with `submit_fg = bg`). Choose
  `on_accent` as a dark ink on the light teal (or `k.c.bg_deep`) so the label contrast stays high.
- Theme switching: simplest is a `theme_pref` in state -> `let dark = match pref { System => cx.system_dark(), Light => false, Dark => true }; let k = kit(dark);`
  (`cx.system_dark()` reflects system appearance live). More automatic: `KitTheme::new(|env| bifrost_kit(env.dark))
  .with_text_scale(cx.system_text_scale())` stored in state, used as `cx.with_kit(&s.theme, |cx| { let k = cx.kit(); ... })`
  (`tokens/theme.rs:133-307`). `KitTheme::fixed(kit)`, `KitTheme::neutral()`, `KitTheme::with_ext(value)`
  exist; `KitEnv { dark, srgb_blend, increased_contrast, accent, text_scale, hour_cycle, touch_controls }`.
  `KitCx::kit(&cx)` outside `with_kit` returns neutral kit for the window env. For an explicit
  forced-dark override with `KitTheme`, build `KitTheme::new(move |env| bifrost_kit(forced.unwrap_or(env.dark)))`
  and replace `s.theme` when the setting changes (new identity invalidates memos/virtual rows).
- `cx.kit()` returns `Rc<Kit>`, so inside `with_kit` either `let k = cx.kit(); build(s, &k)` or keep
  returning `&'static Kit` from `OnceLock`. Fonts: leave `AppSpec.fonts` empty for built-in **Inter**
  (Regular/Medium/SemiBold embedded; `rune` `embedded-fonts` default) and native `ui-monospace` for mono;
  `families: ("Inter", "ui-monospace")` is the default (`tooling.rs:36-41`). `rune_theme_opencode::{FONTS,
  FAMILIES}` (Inter + IBM Plex Mono) is optional if you add that crate. Monospace text:
  `text(s).font(k.ty.mono).color(k.c.text_muted)` or `TextStyle::new(12.0, 500.0).mono()`; tabular digits:
  `TextStyle::new(12.0, 500.0).features("'tnum' 1")` (used in `examples/live-values/src/main.rs:120`).

## 6. Icons (custom static catalog)

- `rune::Icon` is a plain struct `{ name: &'static str, view: f32, body: &'static str }`
  (`crates/rune-text/src/icon.rs:47-70`). For a square `0 0 view view` body, body is inner SVG fragments;
  `Icon::svg(name, "<svg viewBox=\"0 0 24 24\">…</svg>")` takes a root `<svg>` for non-square/non-zero
  viewBoxes. Colors come from `currentColor` (element tint) or explicit `fill="#…"`. Supported subset:
  path, rect, circle, ellipse, line, polyline, polygon, fill/stroke, caps/joins, evenodd, opacity,
  `stroke-width`, groups, `transform`, clipPath. `stroke-linecap`, `stroke-linejoin`, `stroke-width`
  attributes on the path work (e.g. `themes/opencode/src/icons.rs:4` and `crates/rune-kit/examples/shell.rs:20-33`).
- Render with `rune::icon(&MY_ICON, 16.0).color(k.c.icon_muted)` — the size is points. Kit slots take
  `&'static Icon`: `.icon(&ic::PLUS)`, `leading_icon(&ic::SEARCH)`, `IconButton::new(&ic::TRASH)`.
- Existing catalogs: `rune_theme_opencode::icons` (`themes/opencode/src/icons.rs`, add the crate at the
  same rev if used; verified present: `SERVER, SHIELD, GLOBE, REFRESH, PLUS, MAGNIFYING_GLASS,
  SETTINGS_GEAR, TRASH, EDIT, COPY, CHECK, DOWNLOAD, ARROW_UP`, 16- or 20-view bodies; **no** POWER,
  WIFI, BOLT/ARROW_DOWN — define those yourself), and kit's built-in glyphs:
  `rune_kit::glyphs::{CHECK, CHECK_SMALL, CHEVRON_DOWN, CHEVRON_UP, CARET_RIGHT, TRIANGLE_DOWN,
  TRIANGLE_RIGHT, CLOSE, COPY, SEARCH, LOCK, EYE, EYE_OFF, CIRCLE_X, DASH, PLUS, MINUS, CLOCK, …}`
  (`crates/rune-kit-core/src/tokens/glyphs.rs`), mirrored as `k.glyph.{check, chevron_down, close, copy, search, lock, …}`
  (`tokens/kit.rs:153-171`). Kit needs **no** opencode crate to function.
- For Bifrost, declare your own catalog (Lucide-style 24x24 stroke paths render fine with `view: 24.0`
  and explicit `stroke-width="1.8"`); this exact pattern compiles (same shape as `shell.rs:20-33`):

```rust
use rune::Icon;
pub static SERVER: Icon  = Icon { name: "bifrost-server",  view: 24.0, body: r#"<rect x="3" y="4" width="18" height="7" rx="2" stroke="currentColor" stroke-width="1.8" fill="none"/><rect x="3" y="13" width="18" height="7" rx="2" stroke="currentColor" stroke-width="1.8" fill="none"/><path d="M7 7.5h.01M7 16.5h.01" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"/>"# };
pub static SHIELD: Icon  = Icon { name: "bifrost-shield",  view: 24.0, body: r#"<path d="M12 3l7 3v5c0 4.5-3 8-7 10-4-2-7-5.5-7-10V6l7-3z" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" fill="none"/>"# };
pub static BOLT: Icon    = Icon { name: "bifrost-bolt",    view: 24.0, body: r#"<path d="M13 2L4 14h7l-1 8 9-12h-7l1-8z" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" fill="none"/>"# };
pub static REFRESH: Icon = Icon { name: "bifrost-refresh", view: 24.0, body: r#"<path d="M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"# };
pub static POWER: Icon   = Icon { name: "bifrost-power",   view: 24.0, body: r#"<path d="M12 3v9M6.3 6.5a8 8 0 1 0 11.4 0" stroke="currentColor" stroke-width="2" stroke-linecap="round" fill="none"/>"# };
pub static SEARCH: Icon  = Icon { name: "bifrost-search",  view: 24.0, body: r#"<circle cx="11" cy="11" r="6.5" stroke="currentColor" stroke-width="1.8" fill="none"/><path d="M16 16l4.5 4.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"# };
pub static PLUS: Icon    = Icon { name: "bifrost-plus",    view: 24.0, body: r#"<path d="M12 5v14M5 12h14" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"# };
pub static SETTINGS: Icon= Icon { name: "bifrost-settings",view: 24.0, body: r#"<circle cx="12" cy="12" r="3" stroke="currentColor" stroke-width="1.8" fill="none"/><path d="M12 2.5v2.2M12 19.3v2.2M2.5 12h2.2M19.3 12h2.2M5.3 5.3l1.6 1.6M17.1 17.1l1.6 1.6M18.7 5.3l-1.6 1.6M6.9 17.1l-1.6 1.6" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/>"# };
pub static TRASH: Icon   = Icon { name: "bifrost-trash",   view: 24.0, body: r#"<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"# };
pub static EDIT: Icon    = Icon { name: "bifrost-edit",    view: 24.0, body: r#"<path d="M4 20h4L19 9l-4-4L4 16v4zM13.5 6.5l4 4" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" fill="none"/>"# };
pub static COPY: Icon    = Icon { name: "bifrost-copy",    view: 24.0, body: r#"<rect x="8" y="8" width="12" height="12" rx="2" stroke="currentColor" stroke-width="1.8" fill="none"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2" stroke="currentColor" stroke-width="1.8" fill="none"/>"# };
pub static CHECK: Icon   = Icon { name: "bifrost-check",   view: 24.0, body: r#"<path d="M5 12.5l4.5 4.5L19 7.5" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"# };
pub static WIFI: Icon    = Icon { name: "bifrost-wifi",    view: 24.0, body: r#"<path d="M3 9a14 14 0 0 1 18 0M6 12.5a9.5 9.5 0 0 1 12 0M9 16a5 5 0 0 1 6 0" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" fill="none"/><circle cx="12" cy="19.2" r="1.2" fill="currentColor"/>"# };
pub static ARROW_DOWN: Icon = Icon { name: "bifrost-arrow-down", view: 24.0, body: r#"<path d="M12 4v16M5.5 13.5L12 20l6.5-6.5" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"# };
pub static ARROW_UP: Icon   = Icon { name: "bifrost-arrow-up",   view: 24.0, body: r#"<path d="M12 20V4M5.5 10.5L12 4l6.5 6.5" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"# };
```
Runtime SVGs: `Icon::from_restricted_svg(name, raw_svg) -> Result<OwnedIcon, SvgDiagnostic>` and
`icon(owned, 16.0)` work, but static consts are cheaper; `rune::set_icon_swap(Some(fn))` can swap the
catalog globally (not needed).

## 7. Live values & motion (keep short)

- For traffic speed (down/up B/s) and quota bar, `Live`/`LiveText` update **without view rebuilds** and
  need no Waker or poll (`examples/live-values/README.md`, `src/main.rs`):
  - `Live::new(0.0f32)`; clone into producer thread; `live.set(v)` (lock-free, ignores NaN).
  - Bindings: `el().live_opacity(&live_f32)`, `.live_rect(&live_rect)` (controls `[x,y,w,h]` in parent
    points, e.g. meter fill), `.live_fill(&live_color)`, `.live_scale(&live_f32)`, `.live_rotation(&live_angle)`,
    `.live_offset(&live_point)` — optional `.smooth(Spring::new(0.16, 0.0))` (`rune::Spring`).
  - Text: `let speed = LiveText::new("0 B/s");` then `text("000.0 MB/s").key("down-speed").size(96.0, 18.0).truncate().font(TextStyle::new(12.0, 500.0).mono().features("'tnum' 1")).color(k.c.text_muted).live_text(&speed)`;
    `speed.set(format!(...).as_str())`. The authored/placeholder text fixes the layout box; updates paint in place
    (wrapping/eliding variants `live_text_reflow` re-layout without calling `view`). Debug builds warn if the
    element is not plain text (`el/text/effects.rs:10-95`).
  - Put `Live<f32>`/`LiveText` fields in `State` (created in `init`), clone handles into the engine in `setup`
    or `on_ready`; a poll snapshot can still be used for the connection list/state badge.
- Alternative simpler path if rebuilds are fine (ezdlr): poll snapshot every 100ms while connected via
  `tx.wake_after(Duration::from_millis(100))` and return `true` only when numbers changed; speed chip +
  `LineChart` speed history (last 60 samples) render as normal elements. 10 Hz rebuild of a 300-row list
  is wasteful — keep speed in a small keyed child region or use `Live`/`LiveText` for the readout and
  let poll only rebuild when connection state or list changes.
- Spinner/loader animate automatically (`Spinner::new().build(k)`). Buttons/rows in kit already carry kit
  motion; for custom controls add `.motion(Spring::new(0.28, 0.0))` or `.transition(Transition::opacity())`
  and tokens from `rune::tok::motion` (`INSTANT, SNAPPY, DEFAULT, ...`; `crates/rune-core/src/tok.rs`).
  Selected pill flight via `El::matched("sel-id")` is optional — a plain selected fill background is
  what `SidebarRow` and ezdlr's `nav_item` do. `hover_group()` + `group_opacity(0.0, 1.0)` shows row
  action buttons on hover; `.hover_fill(k.c.hover)` / `.hover_border(c)` are paint-only and cost no view
  rebuild.
- Custom-drawn sparkline if LineChart is awkward: rune has a `rune::Shape` vector type (used inside
  LineChart), but no `rune::canvas` API was verified in this rev; `LineChart` (`chart` feature on by
  default) plus the `Live` readout is the verified path. A 20-bar meter from `row()` + `.h(frac*max)` is
  trivial paint-only if you need a custom sparkline.

## 8. Clipboard, opening URLs, announcements

```rust
// Copy (deferred off the UI thread after the handler frame; crates/rune/src/clipboard/tx.rs:166,184)
tx.copy(server.link.clone());
tx.copy_then(server.link.clone(), |s: &mut State, res: Result<(), rune::CopyError>, _tx| { s.toast_message(res.err().map(|e| e.to_string())); });
// Paste (crates/rune/src/clipboard/tx.rs:477): content.text(), .html(), .files(), .url()
tx.read_clipboard(|s: &mut State, content: &rune::ClipboardContent, _tx: &mut rune::Tx| {
    let text = content.text().trim().to_owned();
    if !text.is_empty() { s.import_text = rune::TextEdit::new(text); }
});
// Open URL in browser (crates/rune/src/el/tx/window.rs:345): http/https/mailto only, deferred, returns Result
if let Err(e) = tx.open_url("https://github.com/XTLS/Xray-core/releases") { s.notice = Some(e.to_string()); }
// Local paths: tx.open_path(path) / tx.reveal_path(path) -> Result<(), OpenPathError> (crates/rune/src/open_path.rs:138)
// Screen reader announcement (crates/rune/src/el/tx/window.rs:327)
tx.announce("Connected to Tokyo 01", rune::LiveRegion::Polite);   // or ::Assertive for errors
```
`ClipboardContent` is re-exported at `rune::ClipboardContent`. `App::on_clipboard_change(|s, tx| ..)` is
opt-in (`app/hooks.rs:420`). For open-on-click of links inside `text`, `El::on_press` + `tx.open_url`.

## 9. Pitfalls specific to this rev

- `SidebarRow::badge` takes `String`/`&str`, not `El`; for a colored latency badge use `.trailing(Badge::new("42 ms")
  .variant(BadgeVariant::Subtle).build(&k))`, or `.detail("42 ms")`. `Sidebar::header`/`footer` are outside the
  scroll; section headers stick; `.count(n)` renders "N items" for a11y. SidebarRow labels truncate automatically.
- Custom rows: set `.fill(..)`/`.border(..)` explicitly for selected state (don't rely on `.hover_fill`);
  text truncation needs `text(name).grow(1.0).min_w(0.0).truncate()` and `.min_w(0.0)` on the row/column
  ancestor, else long server names push badges/buttons off screen (`el/text/wrap.rs:88-92`; `.wrap()` is
  text-only; `.max_lines(n)` wraps+elides). Full-width notice bars: don't combine `w_full()` with `mx()` on
  the same element (ezdlr `main.rs:1356-1357`: it grows past the window edge); wrap in `row().w_full().px(20.0)`.
- `TextInput`/`TextArea` default width 280: use `.width(None)` + a growing wrapper (`el().grow(1.0).min_w(0.0)`).
  `TextArea` default Return is submit-like; set `.return_inserts_newline(true)` for link import. Reset
  `TextEdit`s when opening a dialog (`TextEdit::new("")`, `.clear()`, `.replace_text(..)`, `.text: String`,
  `.focused: bool`; `rune-edit/src/document.rs`, `lib.rs:98-108`) and set `edit.focused = true` for autofocus.
- Dialogs: `build(&k, &mut layer)`; default width 480 / height 368pt. `.fit()` for short dialogs; long Settings
  content needs `.body_scrollable(true)` (header/footer pinned) and/or `.height(560.0)`; `.body_padded(true)`
  adds kit padding (ezdlr packs its own sections with `.gap(16.0)` + dividers, `main.rs:1837-2118`). `on_close`
  gets `&mut S` (no Tx); Escape closes via the dialog plus your `AppSpec::on_key` for `open` flags (`main.rs:685-698`).
- Overlays need `root(body, layer)` (fresh `Vec<El>` per view): forgetting it makes Popover/Menu/Tooltip/Toast
  render inline or vanish; `layer.push(ToastRegion::new().toast(t).build(&k))` groups toasts. Every `Menu`,
  `Dialog`, `Popover`, `Select`, `Combobox`, `Tooltip` needs a unique stable key; key custom rows and buttons too.
- Virtual rows: missing `.growth(GrowthSpec::default())`, missing `.scroll(..)` ancestor, extra children, or
  unstable keys panic during layout (with element path) or corrupt handler targets. Never capture `i` in row
  handlers (capture the server id). Builders are `'static`: clone the kit into the closure (`shell.rs:191-194`:
  `let kit = k.clone(); move |s, i| session_row(s, i, &kit)`).
- `Kit::from_palette` leaves `border_active` neutral and focus ring blue unless `PaletteFocus::Accent`; keep
  dark accent light (L≈0.75-0.82) and light accent dark (L≈0.52-0.6) for contrast. Icons in component slots
  are `&'static Icon`: keep the catalog as `pub static` (runtime `OwnedIcon` only works with `rune::icon(owned, size)`).
- `AppSpec::init` must be `fn() -> S` (no captures): use `AppSpec::without_init(..).with_init(move || ..)`,
  `App::new(spec).init(..)` or `.with_state(..)`. `on_ready` gets `&WindowHandle` (not `&mut S`) and is skipped
  headless; use `AppHandle::update`/the waker to reach state. `single_instance(id)` is a free fn returning bool
  (false = forwarded, return early); `App::single_instance_dbus(false)` only opts out of the Linux D-Bus claim.
- Scenes (`const SCENES: &[(&str, fn(&mut State))]`) must be `'static`; check `std::env::args()` for `--scene`
  inside `State::new` to avoid touching real Xray config/state (ezdlr `main.rs:700-745`). `--theme dark|light`
  drives `cx.system_dark()`. `rune::text(..)` takes `String`/`&'static str`: `text(format!(..))` or `.to_owned()`.
- State flow: engine/network work stays on background threads; only a cheap snapshot copy (revision compare)
  touches `view`. No file/network I/O in `view`, handlers, or `poll`. Tests drive `rune::Runtime::new(state, view,
  (w,h), Env { system_dark: true, scale: 2.0 })` with `rt.frame(dt)`, `rt.find("key")`, `rt.update(..)` (ezdlr
  `main.rs:2120-2297`).
