//! The window: a web page (web/) in a Tauri webview. All behaviour is in state.rs.
use std::sync::Mutex;

use serde::Deserialize;

use crate::state::{self, Page, Session, View};

/// Everything the page can ask for.
#[derive(Deserialize)]
#[serde(tag = "type", content = "args", rename_all = "snake_case")]
enum Message {
    Tick,
    Open(Page),
    Power(bool),
    Lamp(String),
    Find,
    Slide(String, u16),
    /// pointer position relative to the wheel centre, and the wheel radius
    Wheel(f32, f32, f32),
    Nudge(i32, i32),
    Pick(u16),
    Use,
    Select(String),
    UsePreset(String),
    Save(String),
    Delete,
}

/// Do one thing and return what the window should now show.
#[tauri::command]
fn act(session: tauri::State<Mutex<Session>>, message: Message) -> View {
    let mut s = session.lock().unwrap();
    match message {
        Message::Tick => s.tick(),
        Message::Open(page) => s.open(page),
        Message::Power(on) => s.power(on),
        Message::Lamp(address) => s.toggle_lamp(&address),
        Message::Find => s.find(),
        Message::Slide(key, value) => s.slide(&key, value),
        Message::Wheel(dx, dy, radius) => {
            let (hue, sat) = state::wheel_pick(dx, dy, radius);
            s.wheel(hue, sat)
        }
        Message::Nudge(hue, sat) => {
            let v = s.view();
            s.wheel((i32::from(v.hue) + hue).rem_euclid(360) as u16, (i32::from(v.sat) + sat).clamp(0, 100) as u16)
        }
        Message::Pick(number) => s.pick(number),
        Message::Use => s.apply_shown(),
        Message::Select(label) => s.select(&label),
        Message::UsePreset(label) => s.use_preset(&label),
        Message::Save(name) => s.save(&name),
        Message::Delete => s.delete(),
    }
    s.view()
}

pub fn open_window() -> Result<(), String> {
    // WebKitGTK shows a blank window on NVIDIA without this
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // SAFETY: nothing else is running yet; Session::new below starts the first thread
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
    }
    let app = tauri::Builder::default()
        .manage(Mutex::new(Session::new()))
        .invoke_handler(tauri::generate_handler![act])
        .build(tauri::generate_context!())
        .map_err(|e| e.to_string())?;
    app.run(|app, event| {
        // the window is gone by now, so disconnecting does not hold it open
        if let tauri::RunEvent::Exit = event {
            tauri::Manager::state::<Mutex<Session>>(app).lock().unwrap().close();
        }
    });
    Ok(())
}
