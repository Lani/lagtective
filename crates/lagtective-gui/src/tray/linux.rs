//! A StatusNotifierItem, which most desktops show. GNOME needs an extension.

use eframe::icon_data::from_png_bytes;
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{MenuItem, StandardItem};

use super::{Choice, Choices, Status, menu};
use crate::APP_ID;

pub struct Tray(Handle<Item>);

struct Item {
    choices: Choices,
    status: Status,
    icons: Vec<ksni::Icon>,
}

impl Tray {
    /// Why there is no icon is for people to read.
    pub fn start(choices: Choices) -> Result<Self, String> {
        let icons: [&[u8]; 3] = [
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
        let item = Item {
            choices,
            status: Status::default(),
            icons: icons.into_iter().filter_map(icon).collect(),
        };
        item.spawn().map(Self).map_err(|_| {
            "This desktop shows no tray icons. On GNOME, the extension “AppIndicator” adds them"
                .to_owned()
        })
    }

    pub fn show(&self, status: Status) {
        self.0.update(|item| item.status = status);
    }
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
            description: self.status.text.replace('&', "&amp;").replace('<', "&lt;"),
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
