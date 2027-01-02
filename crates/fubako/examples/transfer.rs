//! A window to try drag and drop and the file clipboard with: drag the left half to drag the
//! files given as arguments out, drop files on the right half, Ctrl+C, Ctrl+X and Ctrl+V.

use fubako::desktop::transfer::{Action, Device, Event, Picture};
use fubako::desktop::uri_list::Copied;
use fubako::desktop::{transfer, wayland};
use fubako_core::Location;
use iced::widget::{container, mouse_area, row, text};
use iced::{Element, Length, Subscription, Task, keyboard, window};

#[derive(Debug, Clone)]
enum Message {
    Opened(Option<usize>),
    Transfer(Event),
    Press,
    Moved,
    Release,
    Key(keyboard::Key, keyboard::Modifiers),
    Unfocused,
    Done(Result<(), String>),
}

#[derive(Default)]
struct Demo {
    display: Option<usize>,
    device: Option<Device>,
    pressed: bool,
}

fn files() -> Vec<Location> {
    std::env::args().skip(1).map(Location::local).collect()
}

fn update(demo: &mut Demo, message: Message) -> Task<Message> {
    match message {
        Message::Opened(display) => demo.display = display,
        Message::Transfer(event) => {
            println!("{event:?}");
            match event {
                Event::Ready(device) => demo.device = Some(device),
                Event::Over(at) => {
                    if let Some(device) = &demo.device {
                        device.propose((at.x > 200.0).then_some(Action::Move));
                    }
                }
                _ => {}
            }
        }
        Message::Press => demo.pressed = true,
        Message::Release => demo.pressed = false,
        Message::Moved if demo.pressed => {
            demo.pressed = false;
            if let Some(device) = demo.device.clone() {
                let picture = Picture {
                    width: 48,
                    height: 48,
                    scale: 1,
                    pixels: [0x2e, 0x57, 0xe4, 0xff].repeat(48 * 48),
                    copying: [0x5b, 0x9e, 0x2f, 0xff].repeat(48 * 48),
                };
                return window::latest().and_then(move |id| {
                    let (device, picture) = (device.clone(), picture.clone());
                    window::run(id, move |window| {
                        device.drag(window, files(), Some(&picture))
                    })
                    .map(Message::Done)
                });
            }
        }
        Message::Done(result) => println!("Drag {result:?}"),
        Message::Unfocused => {
            if let Some(device) = &demo.device {
                device.renew();
            }
        }
        Message::Key(keyboard::Key::Character(key), modifiers) if modifiers.control() => {
            let Some(device) = &demo.device else {
                return Task::none();
            };
            match key.as_str() {
                "c" | "x" => println!(
                    "Copy {:?}",
                    device.copy(Copied {
                        files: files(),
                        cut: key.as_str() == "x"
                    })
                ),
                "v" => println!("Paste {:?}", device.paste()),
                _ => {}
            }
        }
        Message::Moved | Message::Key(..) => {}
    }
    Task::none()
}

fn view(_: &Demo) -> Element<'_, Message> {
    let half = |label| container(text(label)).center(Length::Fill);
    row![
        mouse_area(half("drag out"))
            .on_press(Message::Press)
            .on_release(Message::Release)
            .on_move(|_| Message::Moved),
        half("drop here"),
    ]
    .into()
}

fn subscription(demo: &Demo) -> Subscription<Message> {
    let mut all = vec![
        iced::event::listen_with(|event, _, _| match event {
            iced::Event::Window(window::Event::Unfocused) => Some(Message::Unfocused),
            _ => None,
        }),
        keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed { key, modifiers, .. } => {
                Some(Message::Key(key, modifiers))
            }
            _ => None,
        }),
    ];
    if let Some(display) = demo.display {
        all.push(
            Subscription::run_with(display, |display| transfer::events(*display))
                .map(Message::Transfer),
        );
    }
    Subscription::batch(all)
}

fn main() -> iced::Result {
    let boot = || {
        let opened = window::latest()
            .and_then(|id| window::run(id, |window| wayland::display(window)))
            .map(Message::Opened);
        (Demo::default(), opened)
    };
    iced::application(boot, update, view)
        .title("transfer")
        .subscription(subscription)
        .window_size((400.0, 200.0))
        .run()
}
