//! Every view × many terminal sizes × overlays: no render errors, and — the core
//! promise — every server is on screen whenever the screen can hold it.

use cgtop::app::{App, Sort};
use cgtop::data::config::Settings;
use cgtop::data::demo::{self, Sim};
use cgtop::data::model::HostState;
use cgtop::data::spec::HostSpec;
use cgtop::data::worker::HostEvent;
use cgtop::ui::theme::{ColorMode, Theme};
use cgtop::ui::{self, layout::ViewMode};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn app(n: usize, mode: ColorMode, view: ViewMode) -> App {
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
        for _ in 0..40 {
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
                    a.zoom = zoom;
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
fn process_view_renders_sorts_and_scrolls() {
    use cgtop::app::ProcSort;
    let mut a = app(3, ColorMode::True, ViewMode::Auto);
    a.open_procs(0);
    assert_eq!(a.procs_ctl, vec![(0, true)], "opening starts the lease");
    for &(w, h) in &[(32, 6), (60, 15), (80, 24), (120, 40), (200, 60)] {
        for sort in ProcSort::ALL {
            a.procs.as_mut().unwrap().sort = sort;
            let text = render(&mut a, w, h);
            assert!(!text.contains("render error"), "{w}x{h} {sort:?}\n{text}");
            if w >= 80 {
                assert!(text.contains("COMMAND") && text.contains("train.py"), "{w}x{h}\n{text}");
            }
        }
    }
    // the selection stays visible while scrolling to the end of a long list
    let n = a.sorted_procs(0, a.procs.as_ref().unwrap().sort).len();
    a.procs.as_mut().unwrap().sel = n - 1;
    a.procs.as_mut().unwrap().sel_pid = None;
    let _ = render(&mut a, 120, 30);
    let v = a.procs.as_ref().unwrap();
    assert!(v.offset <= v.sel && v.sel < v.offset + v.page, "selection off screen: {v:?}");
    // sorted largest first
    a.procs.as_mut().unwrap().sort = ProcSort::Cpu;
    let order = a.sorted_procs(0, ProcSort::Cpu);
    let cpu: Vec<f64> = order.iter().map(|&i| a.hosts[0].procs.as_ref().unwrap().procs[i].cpu).collect();
    assert!(cpu.windows(2).all(|w| w[0] >= w[1]));
    a.close_procs();
    assert_eq!(a.procs_ctl.last(), Some(&(0, false)), "closing ends the lease");
}

/// Dev tool: render every view to ANSI files for visual review or before/after
/// comparison of style changes.  `CGTOP_SNAPSHOTS=dir cargo test --test render -- --ignored`
#[test]
#[ignore = "writes snapshot files; set CGTOP_SNAPSHOTS=dir"]
fn dump_snapshots() {
    let dir = std::env::var("CGTOP_SNAPSHOTS").expect("CGTOP_SNAPSHOTS=dir");
    std::fs::create_dir_all(&dir).unwrap();
    for &(n, w, h) in &[(5, 190, 50), (5, 120, 30), (5, 80, 24), (40, 200, 50), (400, 200, 50)] {
        for view in ViewMode::ALL {
            let mut a = app(n, ColorMode::True, view);
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            ui::draw(&mut a, &mut buf, area, Instant::now());
            let name = format!("{dir}/n{n}_{w}x{h}_{}.ans", view.name());
            std::fs::write(name, cgtop::snapshot::ansi(&buf)).unwrap();
        }
    }
    for (label, zoom, help, procs) in
        [("zoom", true, false, false), ("help", false, true, false), ("procs", false, false, true)]
    {
        let mut a = app(5, ColorMode::True, ViewMode::Auto);
        (a.zoom, a.help) = (zoom, help);
        if procs {
            a.open_procs(1);
        }
        let area = Rect::new(0, 0, 160, 45);
        let mut buf = Buffer::empty(area);
        ui::draw(&mut a, &mut buf, area, Instant::now());
        std::fs::write(format!("{dir}/{label}_160x45.ans"), cgtop::snapshot::ansi(&buf)).unwrap();
    }
}
