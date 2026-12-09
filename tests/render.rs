//! Every view × many terminal sizes × overlays: no render errors, and — the core
//! promise — every server is on screen whenever the screen can hold it.

use cgtop::app::{App, Sort};
use cgtop::data::config::Settings;
use cgtop::data::demo::{self, Sim};
use cgtop::data::model::HostState;
use cgtop::data::spec::HostSpec;
use cgtop::data::worker::HostEvent;
use cgtop::ui::theme::{ColorMode, Look, Theme};
use cgtop::ui::{self, layout::ViewMode};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn app(n: usize, mode: ColorMode, view: ViewMode) -> App {
    app_with(n, mode, view, 40)
}

/// `n` demo servers (one offline) plus a still-connecting one, each with
/// `frames` samples of history.
fn app_with(n: usize, mode: ColorMode, view: ViewMode, frames: usize) -> App {
    let settings = Arc::new(Settings::default());
    let specs = demo::specs(n);
    let mut app = App::new(specs.clone(), settings, Theme::new(mode, false), view, Sort::Config, String::new());
    let now = Instant::now();
    for (i, h) in app.hosts.iter_mut().enumerate() {
        let mut sim = Sim::new(i);
        if sim.down {
            h.apply(
                HostEvent::Down { error: "connection timed out".into(), retry_in: Duration::from_secs(9) },
                now,
                false,
            );
            continue;
        }
        h.apply(HostEvent::Hello(sim.hello(&h.spec.name)), now, false);
        for _ in 0..frames {
            h.apply(HostEvent::Data(Box::new(sim.frame())), now, false);
        }
        h.apply(HostEvent::Procs(Box::new(sim.procs())), now, false);
    }
    // one wide-character name and one host still connecting
    let mut cjk = HostState::new(HostSpec { name: "宽字符主机".into(), ..specs[0].clone() }, now);
    cjk.apply(HostEvent::Connecting, now, false);
    app.hosts.push(cjk);
    app
}

/// Text with runs of spaces collapsed (keycaps pad the footer's key hints).
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn render(app: &mut App, w: u16, h: u16) -> String {
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    ui::draw(app, &mut buf, area, Instant::now());
    cgtop::snapshot::plain(&buf)
}

#[test]
fn all_views_all_sizes_render_cleanly() {
    let sizes = [(32, 6), (40, 10), (80, 24), (100, 30), (120, 40), (160, 45), (250, 70), (400, 120)];
    for n in [1, 3, 7, 25] {
        let mut a = app(n, ColorMode::True, ViewMode::Auto);
        for &(w, h) in &sizes {
            for view in ViewMode::ALL {
                for (zoom, help) in [(false, false), (true, false), (false, true)] {
                    a.view = view;
                    if zoom {
                        a.open_detail(0);
                    } else {
                        a.close_detail();
                    }
                    a.help = help;
                    let text = render(&mut a, w, h);
                    assert_eq!(text.lines().count(), h as usize);
                    assert!(!text.contains("render error"), "n={n} {w}x{h} {view:?} zoom={zoom}\n{text}");
                }
            }
        }
    }
}

#[test]
fn every_server_is_on_one_screen() {
    for (w, h) in [(80, 24), (120, 40), (200, 50)] {
        for n in [5, 12, 30, 60, 120] {
            let mut a = app(n, ColorMode::Mono, ViewMode::Auto);
            let text = render(&mut a, w, h);
            let names: Vec<String> = a.hosts.iter().map(|x| x.titles().0).collect();
            // dense layouts shorten names in the middle and keep the tail
            for name in &names {
                let k = if name.is_ascii() { 3 } else { 2 };
                let probe: String = name.chars().rev().take(k).collect::<Vec<_>>().into_iter().rev().collect();
                assert!(text.contains(&probe), "{name} missing at n={n} {w}x{h} ({})\n{text}", a.level.name());
            }
            assert!(!text.contains("scroll "), "auto view must not scroll at n={n} {w}x{h}");
        }
    }
}

#[test]
fn colour_modes_and_ascii() {
    for mode in [ColorMode::True, ColorMode::C256, ColorMode::C16, ColorMode::Mono] {
        let mut a = app(4, mode, ViewMode::Auto);
        a.theme = Theme::new(mode, mode == ColorMode::C16);
        let area = Rect::new(0, 0, 160, 45);
        let mut buf = Buffer::empty(area);
        ui::draw(&mut a, &mut buf, area, Instant::now());
        let ansi = cgtop::snapshot::ansi(&buf);
        match mode {
            ColorMode::True => assert!(ansi.contains("38;2;")),
            ColorMode::C256 => assert!(ansi.contains("38;5;") && !ansi.contains("38;2;")),
            ColorMode::Mono => assert!(!ansi.contains("38;")),
            ColorMode::C16 => assert!(!ansi.contains("38;2;") && !ansi.contains("38;5;")),
        }
    }
}

#[test]
fn details_show_the_card_with_processes_below() {
    use cgtop::app::ProcSort;
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    let key = |a: &mut App, code: KeyCode| a.on_key(KeyEvent::from(code), Instant::now());
    let mut a = app(3, ColorMode::True, ViewMode::Auto);
    key(&mut a, KeyCode::Enter);
    assert_eq!(a.detail.as_ref().map(|d| d.host), Some(0));
    assert_eq!(a.procs_ctl, vec![(0, true)], "details start the process lease");
    for &(w, h) in &[(32, 6), (60, 15), (80, 24), (120, 40), (200, 60)] {
        for sort in ProcSort::ALL {
            a.sort_procs_by(sort);
            assert_eq!((a.proc_sort, a.proc_rev), (sort, false));
            let text = render(&mut a, w, h);
            assert!(!text.contains("render error"), "{w}x{h} {sort:?}\n{text}");
            if w >= 80 {
                let row = |s: &str| text.lines().position(|l| l.contains(s));
                let (card, table) = (row("SHM"), row("COMMAND"));
                assert!(card.is_some() && card < table, "card first, processes below: {w}x{h}\n{text}");
                // usage and GPU sorts put the training jobs on top
                let busy_first =
                    matches!(sort, ProcSort::Cpu | ProcSort::Mem | ProcSort::Gpu | ProcSort::Vram | ProcSort::GpuId);
                assert!(!busy_first || text.contains("train.py"), "{w}x{h} {sort:?}\n{text}");
                assert!(squash(&text).contains("esc back") && text.contains(" processes"), "footer: {w}x{h}\n{text}");
            }
        }
    }
    // a tall screen keeps the history charts in the card above the processes
    a.sort_procs_by(ProcSort::Cpu);
    let text = render(&mut a, 160, 50);
    let row = |s: &str| text.lines().position(|l| l.contains(s));
    assert!(row("GPU util %").is_some() && row("GPU util %") < row("COMMAND"), "{text}");
    // the selection stays visible while scrolling to the end of a long list
    key(&mut a, KeyCode::End);
    let _ = render(&mut a, 120, 30);
    let n = a.sorted_procs(0).len();
    let d = a.detail.clone().unwrap();
    assert_eq!(d.sel, n - 1);
    assert!(d.offset <= d.sel && d.sel < d.offset + d.page, "selection off screen: {d:?}");
    // sorted largest first
    let order = a.sorted_procs(0);
    let cpu: Vec<f64> = order.iter().map(|&i| a.hosts[0].procs.as_ref().unwrap().procs[i].cpu).collect();
    assert!(cpu.windows(2).all(|w| w[0] >= w[1]));
    // → shows the next server and moves the lease; Esc goes back to the overview
    key(&mut a, KeyCode::Right);
    assert_eq!(a.detail.as_ref().map(|d| d.host), Some(1));
    assert_eq!(a.procs_ctl[1..], [(0, false), (1, true)]);
    key(&mut a, KeyCode::Esc);
    assert!(a.detail.is_none() && a.sel == 1);
    assert_eq!(a.procs_ctl.last(), Some(&(1, false)), "leaving ends the lease");
    assert!(squash(&render(&mut a, 160, 50)).contains("enter details"));
}

#[test]
fn mouse_clicks_wheel_and_buttons() {
    use cgtop::app::{AppEvent, ProcSort};
    use ratatui::crossterm::event::{Event, KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let mouse = |a: &mut App, kind, x: i32, y: i32, t: Instant| {
        let ev = MouseEvent { kind, column: x as u16, row: y as u16, modifiers: KeyModifiers::NONE };
        a.handle(AppEvent::Input(Event::Mouse(ev)), t);
    };
    let left = MouseEventKind::Down(MouseButton::Left);
    let t0 = Instant::now();
    let mut a = app(5, ColorMode::True, ViewMode::Auto);
    let _ = render(&mut a, 160, 45);
    assert_eq!(a.hits.hosts.len(), a.hosts.len(), "every server box is clickable");
    // a click selects a server, a double-click opens its details
    let (x, y, w, h, _) = *a.hits.hosts.iter().find(|r| r.4 == 2).unwrap();
    mouse(&mut a, left, x + w / 2, y + h / 2, t0);
    assert_eq!((a.sel, a.detail.is_none()), (2, true));
    mouse(&mut a, left, x + 1, y + 1, t0 + Duration::from_millis(200));
    assert_eq!(a.detail.as_ref().map(|d| d.host), Some(2));
    assert_eq!(a.procs_ctl.last(), Some(&(2, true)), "details start the process lease");
    // details: a header click sorts, a row click selects, the wheel scrolls
    let _ = render(&mut a, 160, 45);
    let t = a.hits.table.clone().expect("process table geometry");
    assert!(t.rows >= 5, "{t:?}");
    let gpu = t.sorts.iter().find(|s| s.2 == ProcSort::Gpu).unwrap();
    mouse(&mut a, left, gpu.0 + 1, t.header_y, t0);
    assert_eq!((a.proc_sort, a.proc_rev), (ProcSort::Gpu, false));
    mouse(&mut a, left, gpu.0 + 1, t.header_y, t0);
    assert_eq!((a.proc_sort, a.proc_rev), (ProcSort::Gpu, true), "the same header again reverses");
    assert!(render(&mut a, 160, 45).contains("GPU%▲"), "the arrow shows the direction");
    // every column header sorts
    for key in ProcSort::ALL {
        let hit = t.sorts.iter().find(|s| s.2 == key).unwrap_or_else(|| panic!("no header for {key:?}"));
        mouse(&mut a, left, hit.0, t.header_y, t0);
        assert_eq!((a.proc_sort, a.proc_rev), (key, false), "header click sorts by {key:?}");
    }
    // MEM% and RSS both sort by memory, largest first
    let mem: Vec<_> = t.sorts.iter().filter(|s| s.2 == ProcSort::Mem).collect();
    assert_eq!(mem.len(), 2);
    mouse(&mut a, left, mem[1].0 + 2, t.header_y, t0);
    let list = a.hosts[2].procs.clone().unwrap();
    let rss: Vec<f64> = a.sorted_procs(2).iter().map(|&i| list.procs[i].rss).collect();
    assert!(rss.windows(2).all(|w| w[0] >= w[1]), "{rss:?}");
    let shot = render(&mut a, 160, 45);
    assert!(shot.contains("MEM%▼") && shot.contains("RSS▼"), "{shot}");
    // `i` inverts from the keyboard
    a.on_key(ratatui::crossterm::event::KeyEvent::from(KeyCode::Char('i')), t0);
    assert!(a.proc_rev);
    mouse(&mut a, left, gpu.0 + 1, t.header_y, t0);
    assert_eq!((a.proc_sort, a.proc_rev), (ProcSort::Gpu, false), "a new column starts in its natural order");
    mouse(&mut a, left, 30, t.top + 4, t0);
    let _ = render(&mut a, 160, 45);
    assert_eq!(a.detail.as_ref().unwrap().sel, 4);
    mouse(&mut a, MouseEventKind::ScrollDown, 30, t.top, t0);
    let _ = render(&mut a, 160, 45);
    assert_eq!(a.detail.as_ref().unwrap().sel, 7, "the wheel moves three processes");
    // footer hints are buttons: "esc back" leaves the details
    let esc = *a.hits.keys.iter().find(|k| k.3 == KeyCode::Esc).unwrap();
    mouse(&mut a, left, esc.0, esc.2, t0);
    assert!(a.detail.is_none());
    // overview: the wheel moves the selection, "p pause" pauses, a click closes help
    a.sel = 0;
    let _ = render(&mut a, 160, 45);
    mouse(&mut a, MouseEventKind::ScrollDown, 80, 20, t0);
    assert_ne!(a.sel, 0);
    let pause = *a.hits.keys.iter().find(|k| k.3 == KeyCode::Char('p')).unwrap();
    mouse(&mut a, left, pause.1 - 1, pause.2, t0);
    assert!(a.paused);
    a.help = true;
    mouse(&mut a, left, 3, 3, t0);
    assert!(!a.help && a.paused, "a click only closes the help");
    // the wheel and clicks also work in a dense view
    a.view = ViewMode::Rows;
    let _ = render(&mut a, 120, 30);
    let (x, y, ..) = *a.hits.hosts.iter().find(|r| r.4 == 4).unwrap();
    mouse(&mut a, left, x + 2, y, t0 + Duration::from_secs(5));
    assert_eq!(a.sel, 4);
}

/// Look for snapshots: the preset named by `CGTOP_THEME`, else the default.
fn snapshot_theme(mode: ColorMode, ascii: bool) -> Theme {
    match std::env::var("CGTOP_THEME") {
        Ok(name) => Theme::with(mode, ascii, Look::preset(&name).expect("unknown CGTOP_THEME preset")),
        Err(_) => Theme::new(mode, ascii),
    }
}

/// Dev tool: render every view to ANSI files for visual review or before/after
/// comparison of style changes:
/// `CGTOP_SNAPSHOTS=dir [CGTOP_THEME=preset] cargo test --test render -- --ignored`
#[test]
#[ignore = "writes snapshot files; set CGTOP_SNAPSHOTS=dir"]
fn dump_snapshots() {
    let dir = std::env::var("CGTOP_SNAPSHOTS").expect("CGTOP_SNAPSHOTS=dir");
    std::fs::create_dir_all(&dir).unwrap();
    let shot = |a: &mut App, w: u16, h: u16, name: String| {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        ui::draw(a, &mut buf, area, Instant::now());
        std::fs::write(format!("{dir}/{name}.ans"), cgtop::snapshot::ansi(&buf)).unwrap();
    };
    for &(n, w, h) in &[(5, 190, 50), (5, 120, 30), (5, 80, 24), (40, 200, 50), (400, 200, 50)] {
        for view in ViewMode::ALL {
            let mut a = app_with(n, ColorMode::True, view, 150);
            a.theme = snapshot_theme(ColorMode::True, false);
            shot(&mut a, w, h, format!("n{n}_{w}x{h}_{}", view.name()));
        }
    }
    let modes = [
        (ColorMode::True, false, ""),
        (ColorMode::C256, false, "_256"),
        (ColorMode::C16, false, "_16"),
        (ColorMode::Mono, false, "_mono"),
        (ColorMode::True, true, "_ascii"),
    ];
    for (mode, ascii, suffix) in modes {
        for (label, zoom, help) in [("zoom", true, false), ("help", false, true), ("cards", false, false)] {
            let mut a = app_with(5, mode, ViewMode::Auto, 150);
            a.theme = snapshot_theme(mode, ascii);
            a.help = help;
            if zoom {
                a.open_detail(0);
            }
            shot(&mut a, 160, 45, format!("{label}_160x45{suffix}"));
        }
    }
    // README images (docs/*.png): demo servers only
    let readme = |n: usize| {
        let mut a = app_with(n, ColorMode::True, ViewMode::Auto, 150);
        a.hosts.pop(); // the still-connecting wide-name host is for tests
        a.theme = snapshot_theme(ColorMode::True, false);
        a
    };
    shot(&mut readme(6), 172, 48, "readme_overview".into());
    let mut a = readme(6);
    a.open_detail(0);
    shot(&mut a, 160, 45, "readme_details".into());
    for n in [12, 40, 120, 400] {
        shot(&mut readme(n), 200, 50, format!("readme_scale_{n}"));
    }
}
