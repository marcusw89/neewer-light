//! The Bluetooth connection.
use std::{sync::{Arc, Mutex}, time::Duration};

use bluer::{Adapter, AdapterEvent, Device, Uuid, gatt::{WriteOp, remote::{Characteristic, CharacteristicWriteRequest}}};
use eframe::egui;
use futures::StreamExt;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::{protocol::{Kind, power}, store::save_power};

pub const NAME: &str = "NEEWER-GL1C";

pub const WRITE_UUID: Uuid = Uuid::from_u128(0x69400002_b5a3_f393_e0a9_e50e24dcca99);

pub fn switch(on: bool) -> Result<(), String> {
    send_once((Kind::Power, power(on)))?;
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

pub async fn find_light(adapter: &Adapter) -> bluer::Result<Option<Device>> {
    // A light already connected to this PC does not advertise, so look there first.
    for address in adapter.device_addresses().await? {
        let device = adapter.device(address)?;
        if device.name().await?.as_deref() == Some(NAME) && device.is_connected().await? {
            return Ok(Some(device));
        }
    }
    let events = adapter.discover_devices_with_changes().await?;
    let search = async {
        futures::pin_mut!(events);
        while let Some(event) = events.next().await {
            if let AdapterEvent::DeviceAdded(address) = event {
                let device = adapter.device(address)?;
                // BlueZ remembers absent devices; only one that is advertising has a signal strength.
                if device.name().await?.as_deref() == Some(NAME) && device.rssi().await?.is_some() {
                    return Ok(Some(device));
                }
            }
        }
        Ok(None)
    };
    tokio::time::timeout(Duration::from_secs(10), search).await.unwrap_or(Ok(None))
}

/// The light, its control channel, and whether this process opened the connection.
pub type Link = (Device, Characteristic, bool);

pub async fn connect(status: &Status) -> Result<Link, String> {
    let text = |error: bluer::Error| error.to_string();
    status.set("Searching for light...");
    let adapter = bluer::Session::new().await.map_err(text)?.default_adapter().await.map_err(text)?;
    let device = find_light(&adapter).await.map_err(text)?.ok_or("Light not found. Is it on, with its phone app closed?")?;
    let opened = !device.is_connected().await.map_err(text)?;
    if opened {
        device.connect().await.map_err(text)?;
    }
    for service in device.services().await.map_err(text)? {
        for characteristic in service.characteristics().await.map_err(text)? {
            if characteristic.uuid().await.map_err(text)? == WRITE_UUID {
                status.set("Connected");
                return Ok((device, characteristic, opened));
            }
        }
    }
    Err("The light has no control channel".into())
}

/// Keep only the newest command of each kind; the latest action is sent last.
pub fn queue(pending: &mut Vec<(Kind, Vec<u8>)>, command: (Kind, Vec<u8>)) {
    pending.retain(|(kind, _)| *kind != command.0);
    pending.push(command);
}

/// Bluetooth worker. Ends when the sender is dropped, returning the connection
/// for the caller to close, and whether the last commands got through.
pub async fn run_link(mut commands: UnboundedReceiver<(Kind, Vec<u8>)>, status: Status) -> (Option<Link>, Result<(), String>) {
    let mut link: Option<Link> = None;
    let mut pending = Vec::new();
    let mut retried = false;
    let request = CharacteristicWriteRequest { op_type: WriteOp::Command, ..Default::default() };
    loop {
        let result: Result<(), String> = async {
            if !match &link { Some((device, ..)) => device.is_connected().await.unwrap_or(false), None => false } {
                link = Some(connect(&status).await?);
            }
            loop {
                while let Ok(command) = commands.try_recv() {
                    queue(&mut pending, command);
                }
                let Some((_, data)) = pending.first() else { return Ok(()) };
                let (_, characteristic, _) = link.as_ref().unwrap();
                characteristic.write_ext(data, &request).await.map_err(|e| e.to_string())?;
                pending.remove(0); // only once sent, so a retry still has it
                tokio::time::sleep(Duration::from_millis(50)).await; // the light drops commands sent faster than this
            }
        }
        .await;
        match &result {
            Ok(()) => retried = false,
            Err(_) if !retried => {
                retried = true;
                link = None;
                continue;
            }
            Err(error) => {
                retried = false;
                pending.clear();
                link = None;
                while commands.try_recv().is_ok() {}
                status.set(format!("{error} (move a control to retry)"));
            }
        }
        let Some(command) = commands.recv().await else { return (link, result) };
        queue(&mut pending, command);
    }
}

/// Send one command without opening a window.
pub fn send_once(command: (Kind, Vec<u8>)) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let (sender, receiver) = unbounded_channel();
        let _ = sender.send(command); // the receiver is right here
        drop(sender);
        let (link, result) = run_link(receiver, Status(Default::default(), Default::default())).await;
        // leave a connection that an open window is using
        if let Some((device, _, true)) = link {
            let _ = device.disconnect().await;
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
        for command in [(Kind::Colour, vec![1]), (Kind::Power, vec![2]), (Kind::Colour, vec![3])] {
            queue(&mut pending, command);
        }
        assert!(pending.iter().map(|c| c.1[0]).eq([2, 3]));
    }
}
