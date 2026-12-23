//! The window, drawn with Slint (ui.slint). All behaviour is in state.rs.
use std::{cell::RefCell, rc::Rc, time::Duration};

use slint::{Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel};

use crate::state::{self, Page, Rgb, Session, View};

slint::include_modules!();

const PAGES: [Page; 4] = [Page::Cct, Page::Hsi, Page::Scene, Page::Presets];

fn colour([r, g, b]: Rgb) -> Color {
    Color::from_rgb_u8(r, g, b)
}

/// A slider's gradient as a one-pixel-high picture, stretched by the window.
fn track(stops: &[Rgb]) -> Image {
    if stops.is_empty() {
        return Image::default();
    }
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(256, 1);
    for (x, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
        let at = x as f32 / 255.0 * (stops.len() - 1) as f32;
        let i = (at as usize).min(stops.len() - 2);
        let [r, g, b] = std::array::from_fn(|c| (f32::from(stops[i][c]) + (f32::from(stops[i + 1][c]) - f32::from(stops[i][c])) * (at - i as f32)).round() as u8);
        *pixel = Rgba8Pixel { r, g, b, a: 255 };
    }
    Image::from_rgba8(pixels)
}

/// Angle is hue, distance from the centre is saturation; drawn at twice the size for sharpness.
fn wheel() -> Image {
    const SIZE: u32 = 480;
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(SIZE, SIZE);
    let (centre, radius) = (SIZE as f32 / 2.0, SIZE as f32 / 2.0 - 20.0);
    for (i, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
        let (dx, dy) = ((i as u32 % SIZE) as f32 + 0.5 - centre, (i as u32 / SIZE) as f32 + 0.5 - centre);
        let (hue, sat) = state::wheel_pick(dx, dy, radius);
        let [r, g, b] = state::to_rgb(hue, sat);
        // a one-pixel fade keeps the rim smooth
        *pixel = Rgba8Pixel { r, g, b, a: ((radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0) * 255.0) as u8 };
    }
    Image::from_rgba8(pixels)
}

/// Change rows in place where possible: replacing them would end a drag.
fn fill<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() != rows.len() {
        return model.set_vec(rows);
    }
    for (i, row) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}

#[derive(Default)]
struct Models {
    lamps: Rc<VecModel<LampData>>,
    sliders: Rc<VecModel<SliderData>>,
    tiles: Rc<VecModel<TileData>>,
    presets: Rc<VecModel<slint::SharedString>>,
    /// stops and picture of each slider, so unchanged ones are not redrawn
    tracks: RefCell<Vec<(Vec<Rgb>, Image)>>,
}

impl Models {
    fn show(&self, window: &MainWindow, v: View) {
        let app = window.global::<App>();
        fill(&self.lamps, v.lamps.into_iter().map(|l| LampData { address: l.address.into(), label: l.label.into(), on: l.on }).collect());
        let mut tracks = self.tracks.borrow_mut();
        let sliders = v.sliders.into_iter().map(|s| {
            let image = match tracks.iter().find(|t| t.0 == s.track) {
                Some(t) => t.1.clone(),
                None => {
                    tracks.push((s.track.clone(), track(&s.track)));
                    tracks.last().unwrap().1.clone()
                }
            };
            SliderData { key: s.key.into(), value: s.value.into(), low: s.low.into(), high: s.high.into(), text: s.text.into(), track: image, blocks: s.track.is_empty() }
        }).collect();
        fill(&self.sliders, sliders);
        fill(&self.tiles, v.tiles.into_iter().map(|t| TileData { number: t.number.into(), title: t.title.into(), icon: t.icon.into(), chosen: t.chosen }).collect());
        let index = v.presets.iter().position(|p| *p == v.selected).map_or(-1, |i| i as i32);
        fill(&self.presets, v.presets.iter().map(Into::into).collect());

        app.set_heading(v.heading.into());
        app.set_on(v.on);
        app.set_status(v.status.into());
        app.set_connected(v.connected);
        app.set_page(PAGES.iter().position(|p| *p == v.page).unwrap() as i32);
        app.set_can_hsi(v.can_hsi);
        app.set_can_scene(v.can_scene);
        app.set_hue(v.hue.into());
        app.set_sat(v.sat.into());
        app.set_marker(colour(state::to_rgb(v.hue, v.sat)));
        app.set_preview(colour(v.preview));
        app.set_preview_text(v.preview_text.into());
        app.set_selected(v.selected.into());
        app.set_selected_index(index);
        app.set_confirming(v.confirming);
        app.set_use_label(v.use_label.into());
    }
}

pub fn open_window() -> Result<(), String> {
    let text = |e: slint::PlatformError| e.to_string();
    let window = MainWindow::new().map_err(text)?;
    slint::set_xdg_app_id("neewer-light").map_err(text)?;
    let session = Rc::new(RefCell::new(Session::new()));
    let models = Rc::new(Models::default());
    let app = window.global::<App>();
    app.set_lamps(ModelRc::from(models.lamps.clone()));
    app.set_sliders(ModelRc::from(models.sliders.clone()));
    app.set_tiles(ModelRc::from(models.tiles.clone()));
    app.set_presets(ModelRc::from(models.presets.clone()));
    app.set_wheel_image(wheel());

    // do something with the session, then show the result
    let act = {
        let (session, models, weak) = (session.clone(), models.clone(), window.as_weak());
        Rc::new(move |change: &dyn Fn(&mut Session)| {
            let Some(window) = weak.upgrade() else { return };
            let view = {
                let mut session = session.borrow_mut();
                change(&mut session);
                session.view()
            };
            models.show(&window, view);
        })
    };
    macro_rules! on {
        ($callback:ident, |$session:ident $(, $arg:ident)*| $body:expr) => {{
            let act = act.clone();
            window.global::<App>().$callback(move |$($arg),*| act(&|$session: &mut Session| $body));
        }};
    }
    on!(on_open, |s, page| s.open(PAGES[page as usize]));
    on!(on_power, |s, value| s.power(value));
    on!(on_lamp, |s, address| s.toggle_lamp(&address));
    on!(on_find, |s| s.find());
    on!(on_slide, |s, key, value| s.slide(&key, value as u16));
    on!(on_wheel, |s, dx, dy, radius| {
        let (hue, sat) = state::wheel_pick(dx, dy, radius);
        s.wheel(hue, sat)
    });
    on!(on_nudge, |s, hue, sat| {
        let v = s.view();
        s.wheel((i32::from(v.hue) + hue).rem_euclid(360) as u16, (i32::from(v.sat) + sat).clamp(0, 100) as u16)
    });
    on!(on_pick, |s, number| s.pick(number as u16));
    on!(on_use, |s| s.apply_shown());
    on!(on_delete, |s| s.delete());
    {
        let (act, weak) = (act.clone(), window.as_weak());
        app.on_save(move || {
            let name = weak.upgrade().map(|w| w.global::<App>().get_preset_name()).unwrap_or_default();
            act(&|s| s.save(&name));
        });
    }
    {
        let (act, weak) = (act.clone(), window.as_weak());
        app.on_select(move |label| {
            if let Some(w) = weak.upgrade() {
                w.global::<App>().set_preset_name(label.clone());
            }
            act(&|s| s.select(&label));
        });
    }
    {
        let (act, weak) = (act.clone(), window.as_weak());
        app.on_use_preset(move |label| {
            if let Some(w) = weak.upgrade() {
                w.global::<App>().set_preset_name(label.clone());
            }
            act(&|s| s.use_preset(&label));
        });
    }

    act(&|_| {});
    let timer = Timer::default();
    let refresh = act.clone();
    timer.start(TimerMode::Repeated, Duration::from_millis(200), move || refresh(&|s| s.tick()));
    let result = window.run();
    // the window is gone by now, so disconnecting does not hold it open
    session.borrow_mut().close();
    result.map_err(text)
}
