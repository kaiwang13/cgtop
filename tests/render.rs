//! Every view × many terminal sizes × overlays: no render errors, and — the core
//! promise — every server is on screen whenever the screen can hold it.

use clustertop::app::{App, Sort};
use clustertop::config::Settings;
use clustertop::demo::{self, Sim};
use clustertop::model::HostState;
use clustertop::spec::HostSpec;
use clustertop::theme::{ColorMode, Theme};
use clustertop::ui::{self, layout::ViewMode};
use clustertop::worker::HostEvent;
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
    clustertop::snapshot::plain(&buf)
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
        let ansi = clustertop::snapshot::ansi(&buf);
        match mode {
            ColorMode::True => assert!(ansi.contains("38;2;")),
            ColorMode::C256 => assert!(ansi.contains("38;5;") && !ansi.contains("38;2;")),
            ColorMode::Mono => assert!(!ansi.contains("38;")),
            ColorMode::C16 => assert!(!ansi.contains("38;2;") && !ansi.contains("38;5;")),
        }
    }
}
