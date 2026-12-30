mod overlay;
mod trace;

use super::{
    navigation::bold,
    theme::{self, ThemePaint},
};
use iced::{
    widget::{button, column, container, row, rule, text, Space},
    Alignment, Color, Element, Length,
};
use overlay::Overlay;
use trace::Trace;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}
#[derive(Clone, Debug)]
pub enum Action {
    Toggle,
    Move(Corner),
}
struct Running {
    overlay: Overlay,
    trace: Trace,
}
pub struct State {
    corner: Corner,
    running: Option<Running>,
    error: Option<String>,
}
impl Default for State {
    fn default() -> Self {
        let corner = match crate::prefs::fps_corner() {
            0 => Corner::TopLeft,
            2 => Corner::BottomLeft,
            3 => Corner::BottomRight,
            _ => Corner::TopRight,
        };
        Self {
            corner,
            running: None,
            error: None,
        }
    }
}
impl State {
    pub fn stop(&mut self) {
        self.running = None
    }
    pub fn update(&mut self, action: Action) {
        self.error = None;
        match action {
            Action::Toggle if self.running.is_some() => self.stop(),
            Action::Toggle => {
                let start = || -> Result<Running, String> {
                    Ok(Running {
                        overlay: Overlay::new()?,
                        trace: Trace::start()?,
                    })
                };
                match start() {
                    Ok(r) => self.running = Some(r),
                    Err(e) => self.error = Some(e),
                }
            }
            Action::Move(c) => {
                self.corner = c;
                if let Err(e) = crate::prefs::set_fps_corner(c as u32) {
                    self.error = Some(format!("Could not save corner. {e}"))
                }
            }
        }
    }
    pub fn poll(&mut self) {
        let Some(r) = &mut self.running else { return };
        if r.trace.ended() {
            self.stop();
            self.error =
                Some("Windows stopped the frame trace. Enable the counter to retry.".into());
            return;
        }
        let target = overlay::foreground().filter(|_| !r.overlay.hidden());
        let fps = r.trace.sample(target.as_ref().map_or(0, |t| t.pid));
        match (target, fps) {
            (Some(target), Some(fps)) => r.overlay.draw(&target, self.corner, fps),
            _ => r.overlay.hide(),
        }
    }
    pub fn view(&self, dark: bool) -> Element<'_, Action> {
        let p = ThemePaint::get(dark);
        let on = self.running.is_some();
        let status = match &self.running {
            None => "Off",
            Some(r) if r.overlay.hidden() => "Hidden",
            Some(_) => "Enabled",
        };
        let choice = |label: &'static str, c: Corner| {
            let active = self.corner == c;
            button(
                column![
                    text(label).size(14).color(if active {
                        Color::WHITE
                    } else {
                        Color::from_rgb8(193, 209, 230)
                    }),
                    text(if active { "120 FPS" } else { " " })
                        .font(iced::Font::MONOSPACE)
                        .size(18)
                        .color(Color::from_rgb8(132, 255, 204))
                ]
                .align_x(Alignment::Center)
                .spacing(5)
                .width(Length::Fill),
            )
            .padding([12, 4])
            .width(Length::Fill)
            .on_press(Action::Move(c))
            .style(move |_, s| button::Style {
                background: Some(
                    if active {
                        Color::from_rgb8(21, 72, 76)
                    } else if s == button::Status::Hovered {
                        Color::from_rgb8(43, 61, 83)
                    } else {
                        Color::from_rgb8(27, 43, 64)
                    }
                    .into(),
                ),
                border: iced::Border {
                    radius: 8.into(),
                    color: if active {
                        Color::from_rgb8(88, 219, 191)
                    } else {
                        Color::TRANSPARENT
                    },
                    width: 1.,
                },
                ..Default::default()
            })
        };
        let preview = container(
            column![
                row![
                    choice("Top left", Corner::TopLeft),
                    choice("Top right", Corner::TopRight)
                ]
                .spacing(12),
                container(
                    text("Position preview")
                        .color(Color::from_rgb8(169, 190, 211))
                        .size(13)
                )
                .center_x(Length::Fill)
                .padding(8),
                row![
                    choice("Bottom left", Corner::BottomLeft),
                    choice("Bottom right", Corner::BottomRight)
                ]
                .spacing(12)
            ]
            .spacing(8),
        )
        .padding(12)
        .style(|_| container::Style {
            background: Some(Color::from_rgb8(13, 25, 42).into()),
            border: iced::Border {
                radius: 12.into(),
                ..Default::default()
            },
            ..Default::default()
        });
        let mut body=column![
            row![column![text("Game overlay").font(bold()).size(18),text(status).size(14).color(p.text_muted)].spacing(5).width(Length::Fill),
                button(text(if on{"Turn off"}else{"Turn on"}).size(15)).style(theme::btn_primary).on_press(Action::Toggle).padding([10,20])
            ].align_y(Alignment::Center),
            text("Turn on the counter, then switch to your game. It follows the focused DirectX window and lets clicks pass through.").size(14),
        ].spacing(14);
        if let Some(error) = &self.error {
            body = body.push(text(error).size(14).color(theme::on_color(dark)))
        }
        let key = if self.running.as_ref().is_some_and(|r| !r.overlay.hotkey) {
            "Shortcut unavailable. Use Turn off here to stop the overlay."
        } else {
            "Ctrl + Alt + F10   ·   Hide or show while enabled"
        };
        body=body.push(rule::horizontal(1)).push(text("Choose a corner").size(16).font(bold())).push(preview)
        .push(text(key).size(14).font(bold()))
        .push(text("Measures successful DirectX presents over the last second. Use windowed or borderless mode. Exclusive fullscreen and some games may hide the overlay.").size(13).color(p.text_muted))
        .push(Space::new().height(1));
        container(body)
            .width(Length::Fill)
            .padding(18)
            .style(move |_| container::Style {
                background: Some(p.card.into()),
                border: iced::Border {
                    radius: 12.into(),
                    color: p.card_stroke,
                    width: 1.,
                },
                ..Default::default()
            })
            .into()
    }
}
