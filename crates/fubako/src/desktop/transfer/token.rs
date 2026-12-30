//! Tokens that let a program Fubako starts come to the front.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{
    self, XdgActivationTokenV1,
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

use super::{Device, State};
use crate::desktop::wayland;

/// How long a compositor may take. The program starts without a token after that.
const PATIENCE: Duration = Duration::from_millis(500);

/// A token the compositor was asked for.
#[derive(Debug)]
pub struct Pending(Receiver<String>);

impl Pending {
    /// Blocks until it is there.
    pub fn wait(self) -> Option<String> {
        self.0.recv_timeout(PATIENCE).ok()
    }
}

impl Device {
    /// Asks for a token on behalf of `window`, which the user just clicked or typed in.
    pub fn ask_token(&self, window: &dyn iced::window::Window) -> Result<Pending, String> {
        let shared = self.lock();
        let activation = shared.activation.as_ref();
        let activation = activation.ok_or("the compositor gives no activation tokens")?;
        let serial = shared.serial.ok_or("the window has had no input yet")?;
        let seat = shared.seats.first().ok_or("the window has no seat")?;
        let surface = wayland::surface(window, &shared.connection)?;
        let (sender, receiver) = channel();
        let token = activation.get_activation_token(&shared.handle, sender);
        token.set_serial(serial, &seat.proxy);
        token.set_surface(&surface);
        token.commit();
        shared.flush()?;
        Ok(Pending(receiver))
    }
}

impl Dispatch<XdgActivationTokenV1, Sender<String>> for State {
    fn event(
        _: &mut Self,
        asked: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        sender: &Sender<String>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            let _ = sender.send(token);
            asked.destroy();
        }
    }
}

delegate_noop!(State: ignore XdgActivationV1);
