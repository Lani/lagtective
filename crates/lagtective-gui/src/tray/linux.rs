//! A StatusNotifierItem, which most desktops show. GNOME needs an extension.

use std::collections::HashMap;
use std::thread;
use std::time::Duration;

use ashpd::zbus::{Connection, Structure, Variant};
use eframe::icon_data::from_png_bytes;
use futures_lite::future::block_on;
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{MenuItem, StandardItem};

use super::{Choice, Choices, Status, menu};
use crate::APP_ID;

const ICONS: [&[u8]; 3] = [
    include_bytes!(
        "../../../../packaging/linux/icons/hicolor/24x24/apps/com.lani78.Lagtective.png"
    ),
    include_bytes!(
        "../../../../packaging/linux/icons/hicolor/32x32/apps/com.lani78.Lagtective.png"
    ),
    include_bytes!(
        "../../../../packaging/linux/icons/hicolor/48x48/apps/com.lani78.Lagtective.png"
    ),
];

pub struct Tray(Handle<Item>);

struct Item {
    choices: Choices,
    status: Status,
    icons: Vec<ksni::Icon>,
}

impl Tray {
    /// Why there is no icon is for people to read.
    pub fn start(choices: Choices) -> Result<Self, String> {
        let item = Item {
            choices,
            status: Status::default(),
            icons: ICONS.into_iter().filter_map(icon).collect(),
        };
        item.spawn().map(Self).map_err(|_| {
            "This desktop shows no tray icons. On GNOME, the extension “AppIndicator” adds them"
                .to_owned()
        })
    }

    pub fn show(&self, status: Status) {
        self.0.update(|item| item.status = status);
    }

    /// Show a notification of the desktop for some seconds. If there are none,
    /// the menu still has everything.
    pub fn tell(&self, title: &str, text: &str) {
        let (title, text) = (title.to_owned(), text.to_owned());
        thread::spawn(move || {
            if let Ok(connection) = block_on(notify(&title, &text)) {
                // GNOME takes it away when the one who sent it is gone.
                thread::sleep(Duration::from_secs(20));
                drop(connection);
            }
        });
    }
}

async fn notify(title: &str, text: &str) -> ashpd::zbus::Result<Connection> {
    const NAME: &str = "org.freedesktop.Notifications";
    let connection = Connection::session().await?;
    let mut hints = HashMap::from([
        // It is only news now, so it does not stay in a list.
        ("transient", Variant::from(true)),
        ("suppress-sound", Variant::from(true)),
        ("desktop-entry", Variant::from(APP_ID)),
    ]);
    // The desktop only knows the icon by name if it was installed.
    if let Ok(icon) = from_png_bytes(ICONS[2]) {
        let (width, height) = (icon.width as i32, icon.height as i32);
        let image = Structure::from((width, height, width * 4, true, 8, 4, icon.rgba));
        hints.insert("image-data", Variant::from(image));
    }
    let (replaces, icon, actions, timeout) = (0_u32, "", Vec::<&str>::new(), -1_i32);
    // It may contain markup.
    let text = escape(text);
    connection
        .call_method(
            Some(NAME),
            "/org/freedesktop/Notifications",
            Some(NAME),
            "Notify",
            &(
                "Lagtective",
                replaces,
                icon,
                title,
                text,
                actions,
                hints,
                timeout,
            ),
        )
        .await?;
    Ok(connection)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

#[cfg(test)]
pub fn try_notification(title: &str, text: &str) {
    _ = block_on(notify(title, text)).unwrap();
}

fn icon(png: &[u8]) -> Option<ksni::Icon> {
    let icon = from_png_bytes(png).ok()?;
    let pixels = icon.rgba.as_chunks::<4>().0.iter();
    Some(ksni::Icon {
        width: icon.width as i32,
        height: icon.height as i32,
        data: pixels.flat_map(|p| [p[3], p[0], p[1], p[2]]).collect(),
    })
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        APP_ID.to_owned()
    }

    fn title(&self) -> String {
        "Lagtective".to_owned()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Lagtective".to_owned(),
            // It may contain markup.
            description: escape(&self.status.tooltip().replace('\n', " · ")),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
        _ = self.choices.send(Choice::Open);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        // Not all desktops show the tooltip.
        let status = StandardItem {
            label: self.status.text.replace('_', "__"),
            enabled: false,
            ..Default::default()
        };
        let entries = menu(&self.status)
            .into_iter()
            .map(|(choice, name, enabled)| {
                let shortcut = self.status.shortcut.as_ref();
                let shortcut = shortcut.filter(|_| choice == Choice::Mark);
                StandardItem {
                    label: shortcut.map_or(name.to_owned(), |keys| format!("{name} ({keys})")),
                    enabled,
                    activate: Box::new(move |item: &mut Self, _| {
                        _ = item.choices.send(choice);
                    }),
                    ..Default::default()
                }
                .into()
            });
        [status.into(), MenuItem::Separator]
            .into_iter()
            .chain(entries)
            .collect()
    }
}
