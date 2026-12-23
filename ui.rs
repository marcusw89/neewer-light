//! The window, drawn with Iced. All behaviour is in state.rs.
use std::{cell::RefCell, rc::Rc, time::Duration};

use iced::{Background, Border, Color, Element, Font, Length, Point, Rectangle, Renderer, Shadow, Size, Subscription, Theme, Vector, border, mouse};
use iced::widget::{Row, button, canvas, column, container, pick_list, responsive, row, scrollable, space, text, text_input, toggler};

use crate::state::{self, Page, Rgb, Session, Slider, View, icon};

const BG: Color = Color::from_rgb8(0x0e, 0x0e, 0x10);
const PANEL: Color = Color::from_rgb8(0x1e, 0x1e, 0x1e);
const CONTROL: Color = Color::from_rgb8(0x3a, 0x3a, 0x3a);
const ACCENT: Color = Color::from_rgb8(0x00, 0x57, 0xff);
const WEAK: Color = Color::from_rgb8(0x8b, 0x8b, 0x8b);
const INTER: Font = Font::with_name("Inter");
const SEMIBOLD: Font = Font { weight: iced::font::Weight::Semibold, ..INTER };
const ICONS: Font = Font::with_name("Phosphor");

fn colour([r, g, b]: Rgb) -> Color {
    Color::from_rgb8(r, g, b)
}

#[derive(Clone, Debug)]
enum Message {
    Tick,
    Open(Page),
    Power(bool),
    Lamp(String),
    Find,
    Slide(&'static str, u16),
    Wheel(u16, u16),
    Pick(u16),
    Use,
    Select(String),
    UsePreset(String),
    Name(String),
    Save,
    ApplySelected,
    Delete,
}

struct App {
    session: Rc<RefCell<Session>>,
    view: View,
    name: String,
}

impl App {
    fn update(&mut self, message: Message) {
        let mut session = self.session.borrow_mut();
        match message {
            Message::Tick => session.tick(),
            Message::Open(page) => session.open(page),
            Message::Power(on) => session.power(on),
            Message::Lamp(address) => session.toggle_lamp(&address),
            Message::Find => session.find(),
            Message::Slide(key, value) => session.slide(key, value),
            Message::Wheel(hue, sat) => session.wheel(hue, sat),
            Message::Pick(number) => session.pick(number),
            Message::Use => session.apply_shown(),
            Message::Select(label) => {
                session.select(&label);
                self.name = label;
            }
            Message::UsePreset(label) => {
                session.use_preset(&label);
                self.name = label;
            }
            Message::Name(name) => self.name = name,
            Message::Save => session.save(&self.name),
            Message::ApplySelected => {
                let label = self.view.selected.clone();
                session.use_preset(&label);
            }
            Message::Delete => session.delete(),
        }
        self.view = session.view();
    }

    fn view(&self) -> Element<'_, Message> {
        responsive(|size| self.layout(size)).into()
    }

    fn layout(&self, size: Size) -> Element<'_, Message> {
        let v = &self.view;
        let pages = [(Page::Cct, icon::THERMOMETER, "CCT", true), (Page::Hsi, icon::PALETTE, "HSI", v.can_hsi), (Page::Scene, icon::SLATE, "Scene", v.can_scene), (Page::Presets, icon::BOOKMARK, "Presets", true)];
        let rail = pages.into_iter().filter(|p| p.3).fold(column![], |rail, (page, glyph, label, _)| {
            let content = column![text(glyph).font(ICONS).size(24), text(label).size(12)].spacing(4).align_x(iced::Center).width(Length::Fill);
            let chosen = v.page == page;
            rail.push(button(content).padding([10, 0]).on_press(Message::Open(page)).style(move |_, status| flat(if chosen { ACCENT } else if status == button::Status::Hovered { CONTROL } else { PANEL }, 0.0)))
        });
        let rail = container(rail).width(84).height(Length::Fill).style(|_| container::Style { background: Some(PANEL.into()), ..Default::default() });

        let mut lamps = row![
            toggler(v.on).size(28).on_toggle(Message::Power),
            text(if v.on { "On" } else { "Off" }),
        ].spacing(8).align_y(iced::Center);
        for lamp in &v.lamps {
            lamps = lamps.push(pill(text(lamp.label.clone()), lamp.on, Message::Lamp(lamp.address.clone())));
        }
        lamps = lamps.push(pill(text(icon::SEARCH).font(ICONS).size(18), false, Message::Find));
        let header = column![text(v.heading.clone()).font(SEMIBOLD).size(20), lamps.wrap()].spacing(10);

        let body: Element<'_, Message> = if v.page == Page::Presets {
            scrollable(card(self.presets_page())).height(Length::Fill).into()
        } else {
            // room for the rail, the control column and something beside it
            let wide = size.width >= 724.0;
            let controls = column![card(self.quick_presets()), self.controls()].spacing(12);
            let beside: Option<Element<'_, Message>> = if v.page == Page::Scene {
                Some(card(self.tiles()))
            } else if wide {
                Some(self.preview())
            } else {
                None
            };
            if wide {
                row![
                    scrollable(container(controls).padding(iced::Padding { right: 12.0, ..Default::default() })).width(340).height(Length::Fill),
                    scrollable(column![].push(beside)).width(Length::Fill).height(Length::Fill),
                ].spacing(12).into()
            } else {
                scrollable(column![].push(beside).push(controls).spacing(12)).height(Length::Fill).into()
            }
        };

        // green when connected, amber while searching or after a problem
        let dot = if v.connected { Color::from_rgb8(0x4a, 0xd2, 0x8a) } else { Color::from_rgb8(0xf0, 0xb4, 0x4c) };
        let status = row![
            container(space().width(8).height(8)).style(move |_| container::Style { background: Some(dot.into()), border: border::rounded(4.0), ..Default::default() }),
            text(v.status.clone()).size(12).color(WEAK),
        ].spacing(8).align_y(iced::Center);

        let main = container(column![header, body, status].spacing(12)).padding(12).width(Length::Fill).height(Length::Fill);
        row![rail, main].into()
    }

    fn controls(&self) -> Element<'_, Message> {
        let v = &self.view;
        let mut cards = column![].spacing(12);
        if v.page == Page::Hsi {
            let wheel = canvas(Wheel { hue: v.hue, sat: v.sat }).width(240).height(240);
            cards = cards.push(card(container(wheel).center_x(Length::Fill)));
        }
        for slider in &v.sliders {
            cards = cards.push(card(slider_row(slider)));
        }
        let label = container(text(v.use_label)).center_x(Length::Fill);
        cards.push(button(label).padding(10).on_press(Message::Use).style(|_, _| flat(ACCENT, 8.0))).into()
    }

    fn tiles(&self) -> Element<'_, Message> {
        let tiles = self.view.tiles.iter().fold(Row::new().spacing(8), |all, tile| {
            let chosen = tile.chosen;
            let circle = button(container(text(tile.icon).font(ICONS).size(26)).center(Length::Fill))
                .width(50).height(50).padding(0).on_press(Message::Pick(tile.number))
                .style(move |_, _| flat(if chosen { ACCENT } else { CONTROL }, 25.0));
            let name = text(tile.title).size(11).color(if chosen { Color::WHITE } else { WEAK });
            all.push(column![circle, name].spacing(6).align_x(iced::Center).width(76))
        });
        tiles.wrap().into()
    }

    fn quick_presets(&self) -> Element<'_, Message> {
        let selected = (!self.view.selected.is_empty()).then(|| self.view.selected.clone());
        let list = pick_list(self.view.presets.clone(), selected, Message::UsePreset).placeholder("Choose a preset").width(Length::Fill).padding(8);
        let name = text_input("Preset name", &self.name).on_input(Message::Name).on_submit(Message::Save).padding(8);
        column![text("Preset"), list, row![name, plain("Save", Message::Save)].spacing(8)].spacing(8).into()
    }

    fn presets_page(&self) -> Element<'_, Message> {
        let v = &self.view;
        let name = text_input("Preset name", &self.name).on_input(Message::Name).on_submit(Message::Save).padding(8);
        let delete = if v.confirming { "Confirm delete" } else { "Delete" };
        let mut list = column![
            text("Name (an existing one is replaced)").size(12).color(WEAK),
            name,
            row![plain("Save", Message::Save), plain("Apply", Message::ApplySelected), plain(delete, Message::Delete)].spacing(8),
        ].spacing(8);
        for label in &v.presets {
            let chosen = *label == v.selected;
            let content = row![text(icon::BULB).font(ICONS).size(18), text(label.clone())].spacing(10);
            list = list.push(button(content).width(Length::Fill).padding(14).on_press(Message::Select(label.clone()))
                .style(move |_, status| flat(if chosen { ACCENT } else if status == button::Status::Hovered { CONTROL } else { PANEL }, 8.0)));
        }
        list.into()
    }

    fn preview(&self) -> Element<'_, Message> {
        let fill = colour(self.view.preview);
        let square = container(space().width(320).height(320)).style(move |_| container::Style { background: Some(fill.into()), border: border::rounded(16.0), ..Default::default() });
        container(column![square, text(self.view.preview_text.clone()).color(WEAK)].spacing(10).align_x(iced::Center))
            .center_x(Length::Fill).padding(24).into()
    }
}

fn flat(background: Color, radius: f32) -> button::Style {
    button::Style { background: Some(Background::Color(background)), text_color: Color::WHITE, border: border::rounded(radius), ..Default::default() }
}

fn plain<'a>(label: &'a str, message: Message) -> Element<'a, Message> {
    button(text(label)).padding([8, 14]).on_press(message).style(|_, _| flat(CONTROL, 8.0)).into()
}

fn pill<'a>(content: impl Into<Element<'a, Message>>, chosen: bool, message: Message) -> Element<'a, Message> {
    button(content).padding([7, 12]).on_press(message).style(move |_, _| flat(if chosen { ACCENT } else { CONTROL }, 8.0)).into()
}

/// A rounded panel with a soft shadow.
fn card<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content).padding(14).width(Length::Fill).style(|_| container::Style {
        background: Some(PANEL.into()),
        border: Border { color: Color::from_rgba(1.0, 1.0, 1.0, 0.05), width: 1.0, radius: 12.0.into() },
        shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, 0.6), offset: Vector::new(0.0, 6.0), blur_radius: 18.0 },
        ..Default::default()
    }).into()
}

fn slider_row(slider: &Slider) -> Element<'_, Message> {
    let step = |label: &'static str, value: u16| button(container(text(label).size(18)).center(Length::Fill))
        .width(28).height(28).padding(0).on_press(Message::Slide(slider.key, value)).style(|_, _| flat(CONTROL, 14.0));
    let track = canvas(Track(slider.clone())).width(Length::Fill).height(28);
    let controls = row![step("−", slider.value.saturating_sub(1).max(slider.low)), track, step("+", (slider.value + 1).min(slider.high))].spacing(8);
    column![container(text(slider.text.clone())).center_x(Length::Fill), controls].spacing(10).into()
}

/// The pointer while the button is held, if the press started on this canvas.
fn dragged(held: &mut bool, event: &iced::Event, bounds: Rectangle, cursor: mouse::Cursor) -> Option<Point> {
    match event {
        iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => *held = cursor.is_over(bounds),
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => *held = false,
        iced::Event::Mouse(mouse::Event::CursorMoved { .. }) => {}
        _ => return None,
    }
    let point = cursor.position()?;
    held.then(|| Point::new(point.x - bounds.x, point.y - bounds.y))
}

struct Track(Slider);

impl canvas::Program<Message> for Track {
    type State = bool;

    fn update(&self, held: &mut bool, event: &iced::Event, bounds: Rectangle, cursor: mouse::Cursor) -> Option<canvas::Action<Message>> {
        let point = dragged(held, event, bounds, cursor)?;
        let s = &self.0;
        let at = ((point.x - 3.0) / (bounds.width - 6.0)).clamp(0.0, 1.0);
        let value = s.low + (at * f32::from(s.high - s.low)).round() as u16;
        Some(canvas::Action::publish(Message::Slide(s.key, value)).and_capture())
    }

    fn draw(&self, _: &bool, renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        let s = &self.0;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let (width, middle) = (bounds.width - 6.0, bounds.height / 2.0);
        let at = f32::from(s.value - s.low) / f32::from((s.high - s.low).max(1));
        if s.track.is_empty() {
            let count = f32::from(s.high - s.low + 1).min(20.0);
            let each = width / count;
            for i in 0..count as u16 {
                let lit = f32::from(i) + 0.5 <= at * (count - 1.0) + 0.5;
                let block = canvas::Path::rounded_rectangle(Point::new(3.0 + f32::from(i) * each, middle - 6.0), Size::new(each - 3.0, 12.0), 2.0.into());
                frame.fill(&block, if lit { Color::from_rgb8(0x86, 0xdc, 0xf5) } else { CONTROL });
            }
        } else {
            let mut fade = canvas::gradient::Linear::new(Point::new(3.0, middle), Point::new(3.0 + width, middle));
            for (i, stop) in s.track.iter().enumerate() {
                fade = fade.add_stop(i as f32 / (s.track.len() - 1) as f32, colour(*stop));
            }
            frame.fill_rectangle(Point::new(3.0, middle - 6.0), Size::new(width, 12.0), fade);
        }
        let handle = canvas::Path::rounded_rectangle(Point::new(at * width, middle - 12.0), Size::new(7.0, 24.0), 3.5.into());
        frame.fill(&handle, Color::WHITE);
        vec![frame.into_geometry()]
    }
}

/// Angle is hue, distance from the centre is saturation.
struct Wheel { hue: u16, sat: u16 }

impl canvas::Program<Message> for Wheel {
    type State = bool;

    fn update(&self, held: &mut bool, event: &iced::Event, bounds: Rectangle, cursor: mouse::Cursor) -> Option<canvas::Action<Message>> {
        let point = dragged(held, event, bounds, cursor)?;
        let radius = bounds.width / 2.0 - 10.0;
        let (hue, sat) = state::wheel_pick(point.x - bounds.width / 2.0, point.y - bounds.height / 2.0, radius);
        Some(canvas::Action::publish(Message::Wheel(hue, sat)).and_capture())
    }

    fn draw(&self, _: &bool, renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let (centre, radius) = (frame.center(), bounds.width / 2.0 - 10.0);
        let edge = |hue: f32, r: f32| centre + Vector::new(hue.to_radians().cos(), -hue.to_radians().sin()) * r;
        // wedges that fade from white in the middle to the full hue at the rim
        for degree in (0..360u16).step_by(2) {
            let (from, to) = (f32::from(degree), f32::from(degree) + 2.6);
            let wedge = canvas::Path::new(|p| {
                p.move_to(centre);
                p.line_to(edge(from, radius));
                p.line_to(edge(to, radius));
                p.close();
            });
            let fade = canvas::gradient::Linear::new(centre, edge(from + 1.0, radius)).add_stop(0.0, Color::WHITE).add_stop(1.0, colour(state::to_rgb(degree + 1, 100)));
            frame.fill(&wedge, fade);
        }
        let marker = canvas::Path::circle(edge(f32::from(self.hue), radius * f32::from(self.sat) / 100.0), 9.0);
        frame.fill(&marker, colour(state::to_rgb(self.hue, self.sat)));
        frame.stroke(&marker, canvas::Stroke::default().with_color(Color::WHITE).with_width(3.0));
        vec![frame.into_geometry()]
    }
}

pub fn open_window() -> Result<(), String> {
    let session = Rc::new(RefCell::new(Session::new()));
    let shared = session.clone();
    let boot = move || App { session: shared.clone(), view: shared.borrow().view(), name: String::new() };
    let theme = Theme::custom("Neewer", iced::theme::Palette { background: BG, text: Color::WHITE, primary: ACCENT, ..iced::theme::Palette::DARK });
    let result = iced::application(boot, App::update, App::view)
        .title("Neewer Light")
        .theme(move |_: &App| theme.clone())
        .subscription(|_: &App| -> Subscription<Message> { iced::time::every(Duration::from_millis(200)).map(|_| Message::Tick) })
        .font(include_bytes!("fonts/Inter-Regular.ttf").as_slice())
        .font(include_bytes!("fonts/Inter-SemiBold.ttf").as_slice())
        .font(include_bytes!("fonts/Phosphor.ttf").as_slice())
        .default_font(INTER)
        .antialiasing(true)
        .window(iced::window::Settings {
            size: Size::new(960.0, 720.0),
            min_size: Some(Size::new(360.0, 420.0)),
            platform_specific: iced::window::settings::PlatformSpecific { application_id: "neewer-light".into(), ..Default::default() },
            ..Default::default()
        })
        .run();
    // the window is gone by now, so disconnecting does not hold it open
    session.borrow_mut().close();
    result.map_err(|e| e.to_string())
}
