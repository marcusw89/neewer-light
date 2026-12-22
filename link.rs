//! The Bluetooth connection.
use std::{sync::{Arc, Mutex}, time::Duration};

use bluer::{Adapter, AdapterEvent, Address, Device, Uuid, gatt::{WriteOp, remote::{Characteristic, CharacteristicWriteRequest}}};
use eframe::egui;
use futures::StreamExt;
use tokio::{sync::mpsc::{UnboundedReceiver, unbounded_channel}, time::Instant};

use crate::{lights::{self, Action, Model}, protocol::Kind, store::{Devices, load_devices, save_devices, save_power}};

pub const WRITE_UUID: Uuid = Uuid::from_u128(0x69400002_b5a3_f393_e0a9_e50e24dcca99);

pub enum Request {
    Send(Action),
    /// Connect to newly ticked lights, drop unticked ones and look for new ones.
    Sync,
}

pub fn switch(on: bool) -> Result<(), String> {
    send_once(Action::Power(on))?;
    save_power(on).map_err(|e| format!("Could not save the power state: {e}"))
}

#[derive(Clone)]
pub struct Status(pub Arc<Mutex<String>>, pub egui::Context);

impl Status {
    pub fn set(&self, text: impl Into<String>) {
        *self.0.lock().unwrap() = text.into();
        self.1.request_repaint();
    }
    pub fn get(&self) -> String {
        self.0.lock().unwrap().clone()
    }
}

/// A connected light.
pub struct Light {
    address: Address,
    name: String,
    model: Model,
    device: Device,
    characteristic: Characteristic,
    /// whether this process opened the connection
    opened: bool,
}

impl Light {
    pub async fn close(self) {
        let _ = self.device.disconnect().await;
    }
}

/// Lights already connected to this PC and lights now advertising.
/// Waits for all of `wanted`, but only briefly once there is something to work with.
async fn discover(adapter: &Adapter, wanted: &[String], search: bool) -> bluer::Result<Vec<(Device, String)>> {
    let mut found: Vec<(Device, String)> = Vec::new();
    // A light already connected to this PC does not advertise, so look there first.
    for address in adapter.device_addresses().await? {
        let device = adapter.device(address)?;
        if let Some(name) = device.name().await?.filter(|n| lights::is_light(n)) {
            if device.is_connected().await? {
                found.push((device, name));
            }
        }
    }
    let all = |found: &[(Device, String)]| !wanted.is_empty() && wanted.iter().all(|w| found.iter().any(|f| f.0.address().to_string() == *w));
    if !search && all(&found) {
        return Ok(found);
    }
    let events = adapter.discover_devices_with_changes().await?;
    futures::pin_mut!(events);
    let start = Instant::now();
    loop {
        // a search, or the very first run, listens long enough to hear every light
        let seconds = if search || wanted.is_empty() { 5 } else if found.is_empty() { 10 } else { 3 };
        let Ok(Some(event)) = tokio::time::timeout_at(start + Duration::from_secs(seconds), events.next()).await else { break };
        if let AdapterEvent::DeviceAdded(address) = event {
            let device = adapter.device(address)?;
            // BlueZ remembers absent devices; only one that is advertising has a signal strength.
            if found.iter().all(|f| f.0.address() != address) && device.rssi().await?.is_some() {
                if let Some(name) = device.name().await?.filter(|n| lights::is_light(n)) {
                    found.push((device, name));
                }
            }
        }
        if !search && all(&found) {
            break;
        }
    }
    Ok(found)
}

async fn connect(device: Device, name: String) -> bluer::Result<Option<Light>> {
    let opened = !device.is_connected().await?;
    if opened {
        device.connect().await?;
    }
    for service in device.services().await? {
        for characteristic in service.characteristics().await? {
            if characteristic.uuid().await? == WRITE_UUID {
                let (address, model) = (device.address(), lights::model(&name));
                return Ok(Some(Light { address, name, model, device, characteristic, opened }));
            }
        }
    }
    Ok(None)
}

fn connected(links: &[Light], status: &Status) {
    let names: Vec<&str> = links.iter().map(|l| lights::model_name(&l.name)).collect();
    status.set(format!("Connected: {}", names.join(", ")));
}

/// Make `links` match the ticked lights that can be reached. Fails only if that is none.
async fn sync(links: &mut Vec<Light>, status: &Status, search: bool) -> Result<(), String> {
    let text = |error: bluer::Error| error.to_string();
    let ticked = |devices: &Devices, address: &str| devices.get(address).is_none_or(|d| d.1);
    let mut devices = load_devices();
    for light in std::mem::take(links) {
        if !ticked(&devices, &light.address.to_string()) {
            let _ = light.device.disconnect().await; // frees it for the phone app
        } else if light.device.is_connected().await.unwrap_or(false) {
            links.push(light);
        }
    }
    let wanted: Vec<String> = devices.iter().filter(|d| d.1.1).map(|d| d.0.clone()).collect();
    status.set("Searching for lights...");
    let adapter = bluer::Session::new().await.map_err(text)?.default_adapter().await.map_err(text)?;
    let found = discover(&adapter, &wanted, search).await.map_err(text)?;

    let mut failed = Vec::new();
    for (device, name) in &found {
        devices.entry(device.address().to_string()).or_insert((name.clone(), true)).0.clone_from(name);
    }
    // read again so a box ticked during the search is not undone
    for (address, (_, on)) in load_devices() {
        if let Some(known) = devices.get_mut(&address) {
            known.1 = on;
        }
    }
    save_devices(&devices).map_err(|e| format!("Could not save the list of lights: {e}"))?;
    for (device, name) in found {
        if ticked(&devices, &device.address().to_string()) && links.iter().all(|l| l.address != device.address()) {
            match connect(device, name.clone()).await {
                Ok(Some(light)) => links.push(light),
                Ok(None) => failed.push(format!("{name} has no control channel")),
                Err(error) => failed.push(format!("{name}: {error}")),
            }
        }
    }
    if links.is_empty() {
        return Err(failed.pop().unwrap_or_else(|| "No light found. Is it on, ticked, and its phone app closed?".into()));
    }
    connected(links, status);
    Ok(())
}

/// Send to every light that can do it. Fails only if none took it.
async fn deliver(action: &Action, links: &mut Vec<Light>, status: &Status) -> Result<(), String> {
    let request = CharacteristicWriteRequest { op_type: WriteOp::Command, ..Default::default() };
    let (mut sent, mut failed) = (Vec::new(), Vec::new());
    // a second round reconnects and tries the ones that failed
    for round in 0..2 {
        failed.clear();
        for light in links.iter() {
            let packets = light.model.encode(action, light.address.0);
            if packets.is_empty() || sent.contains(&light.address) {
                continue;
            }
            let mut result = Ok(());
            for data in packets {
                result = light.characteristic.write_ext(&data, &request).await;
                tokio::time::sleep(Duration::from_millis(50)).await; // a light drops commands sent faster than this
                if result.is_err() {
                    break;
                }
            }
            match result {
                Ok(()) => sent.push(light.address),
                Err(error) => failed.push((light.address, format!("{}: {error}", lights::model_name(&light.name)))),
            }
        }
        if failed.is_empty() {
            break;
        }
        links.retain(|l| failed.iter().all(|f| f.0 != l.address));
        if round == 0 {
            let _ = sync(links, status, false).await; // what is still missing is reported below
        }
    }
    let problems: Vec<String> = failed.into_iter().map(|f| f.1).collect();
    match (sent.is_empty(), problems.is_empty()) {
        (true, true) => Err("None of the ticked lights can do that".into()),
        (true, false) => Err(problems.join("; ")),
        (false, false) => {
            eprintln!("{}", problems.join("; "));
            status.set(problems.join("; "));
            Ok(())
        }
        (false, true) => Ok(()),
    }
}

/// Keep only the newest command of each kind; the latest action is sent last.
pub fn queue(pending: &mut Vec<Request>, request: Request) {
    let kind = |request: &Request| match request {
        Request::Sync => None,
        Request::Send(Action::Power(_)) => Some(Kind::Power),
        Request::Send(Action::Colour(_)) => Some(Kind::Colour),
        Request::Send(Action::White(_)) => Some(Kind::White),
        Request::Send(Action::Effect(_) | Action::Scene(_)) => Some(Kind::Effect),
    };
    pending.retain(|old| kind(old) != kind(&request));
    pending.push(request);
}

/// Bluetooth worker. Ends when the sender is dropped, returning the connections
/// for the caller to close, and whether the last commands got through.
pub async fn run_link(mut requests: UnboundedReceiver<Request>, status: Status) -> (Vec<Light>, Result<(), String>) {
    let mut links = Vec::new();
    let mut pending = Vec::new();
    let mut result = sync(&mut links, &status, false).await;
    loop {
        while let Ok(request) = requests.try_recv() {
            queue(&mut pending, request);
        }
        if !pending.is_empty() {
            result = match pending.remove(0) {
                Request::Sync => sync(&mut links, &status, true).await,
                Request::Send(action) => {
                    let mut lost = links.is_empty();
                    for light in &links {
                        lost |= !light.device.is_connected().await.unwrap_or(false);
                    }
                    let ready = if lost { sync(&mut links, &status, false).await } else { Ok(()) };
                    match ready {
                        Ok(()) => deliver(&action, &mut links, &status).await,
                        error => error,
                    }
                }
            };
        }
        if let Err(error) = &result {
            status.set(format!("{error} (move a control to retry)"));
        }
        if pending.is_empty() {
            let Some(request) = requests.recv().await else { return (links, result) };
            queue(&mut pending, request);
        }
    }
}

/// Send one command without opening a window.
pub fn send_once(action: Action) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let (sender, receiver) = unbounded_channel();
        let _ = sender.send(Request::Send(action)); // the receiver is right here
        drop(sender);
        let (links, result) = run_link(receiver, Status(Default::default(), Default::default())).await;
        // leave connections that an open window is using
        for light in links.iter().filter(|l| l.opened) {
            let _ = light.device.disconnect().await;
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_command_of_each_kind_wins() {
        let mut pending = Vec::new();
        for action in [Action::Colour([1, 1, 1]), Action::Power(true), Action::Colour([2, 2, 2])] {
            queue(&mut pending, Request::Send(action));
        }
        queue(&mut pending, Request::Sync);
        assert!(matches!(&pending[..], [Request::Send(Action::Power(true)), Request::Send(Action::Colour([2, 2, 2])), Request::Sync]));
    }
}
