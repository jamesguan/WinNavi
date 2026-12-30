use super::{
    navigation::bold,
    theme::{self, ThemePaint},
};
use iced::{
    keyboard::{
        key::{Code, Named, Physical},
        Event as KeyEvent, Key,
    },
    widget::{button, column, container, row, text, Column, Row},
    Alignment, Border, Color, Element, Length,
};
use std::{collections::HashMap, time::Instant};
use Code::*;

type Cap = (Code, &'static str);
type Item = Element<'static, Action>;
macro_rules! keys {
    ($($key:ident:$label:literal),*) => { &[$(($key,$label)),*] };
}
const MEDIA: &[Cap] = keys![MediaStop:"Stop",MediaTrackPrevious:"Previous",MediaPlayPause:"Play / Pause",MediaTrackNext:"Next",AudioVolumeMute:"Mute",AudioVolumeDown:"Vol −",AudioVolumeUp:"Vol +"];
const MAIN: &[&[Cap]] = &[
    keys![Escape:"Esc",F1:"F1",F2:"F2",F3:"F3",F4:"F4",F5:"F5",F6:"F6",F7:"F7",F8:"F8",F9:"F9",F10:"F10",F11:"F11",F12:"F12"],
    keys![Backquote:"~",Digit1:"1",Digit2:"2",Digit3:"3",Digit4:"4",Digit5:"5",Digit6:"6",Digit7:"7",Digit8:"8",Digit9:"9",Digit0:"0",Minus:"-",Equal:"=",Backspace:"Back"],
    keys![Tab:"Tab",KeyQ:"Q",KeyW:"W",KeyE:"E",KeyR:"R",KeyT:"T",KeyY:"Y",KeyU:"U",KeyI:"I",KeyO:"O",KeyP:"P",BracketLeft:"[",BracketRight:"]",Backslash:"\\"],
    keys![CapsLock:"Caps",KeyA:"A",KeyS:"S",KeyD:"D",KeyF:"F",KeyG:"G",KeyH:"H",KeyJ:"J",KeyK:"K",KeyL:"L",Semicolon:";",Quote:"'",Enter:"Enter"],
    keys![ShiftLeft:"Shift",KeyZ:"Z",KeyX:"X",KeyC:"C",KeyV:"V",KeyB:"B",KeyN:"N",KeyM:"M",Comma:",",Period:".",Slash:"/",ShiftRight:"Shift"],
    keys![ControlLeft:"Ctrl",SuperLeft:"Win",AltLeft:"Alt",Space:"Space",AltRight:"Alt",SuperRight:"Win",ContextMenu:"Menu",ControlRight:"Ctrl"],
];
const NAV: &[&[Cap]] = &[
    keys![PrintScreen:"Prt",ScrollLock:"Scr",Pause:"Pau"],
    keys![Insert:"Ins",Home:"Hm",PageUp:"Pg↑"],
    keys![Delete:"Del",End:"End",PageDown:"Pg↓"],
    &[],
    keys![ArrowUp:"↑"],
    keys![ArrowLeft:"←",ArrowDown:"↓",ArrowRight:"→"],
];
const PAD: &[&[Cap]] = &[
    &[],
    keys![NumLock:"Num",NumpadDivide:"/",NumpadMultiply:"*",NumpadSubtract:"-"],
    keys![Numpad7:"7",Numpad8:"8",Numpad9:"9",NumpadAdd:"+"],
    keys![Numpad4:"4",Numpad5:"5",Numpad6:"6"],
    keys![Numpad1:"1",Numpad2:"2",Numpad3:"3",NumpadEnter:"Ent"],
    keys![Numpad0:"0",NumpadDecimal:"."],
];
const MANUAL: [&str; 5] = [
    "Profile",
    "Brightness",
    "Win lock",
    "Fn",
    "Tournament switch",
];
fn layout() -> impl Iterator<Item = Cap> {
    MAIN.iter()
        .chain(NAV)
        .chain(PAD)
        .flat_map(|r| r.iter())
        .chain(MEDIA)
        .copied()
}
#[derive(Debug, Clone)]
pub enum Action {
    Change(Code, bool),
    Focus(bool),
    Reset,
    Check(usize),
}

// Keep only physical codes from focused window events. Never retain text.
pub fn input(event: iced::Event) -> Option<Action> {
    let (physical, key, down) = match event {
        iced::Event::Window(iced::window::Event::Unfocused) => return Some(Action::Focus(false)),
        iced::Event::Window(iced::window::Event::Focused) => return Some(Action::Focus(true)),
        iced::Event::Keyboard(KeyEvent::KeyPressed {
            physical_key,
            key,
            repeat: false,
            ..
        }) => (physical_key, key, true),
        iced::Event::Keyboard(KeyEvent::KeyReleased {
            physical_key, key, ..
        }) => (physical_key, key, false),
        _ => return None,
    };
    let code = match key {
        Key::Named(Named::AudioVolumeUp) => AudioVolumeUp,
        Key::Named(Named::AudioVolumeDown) => AudioVolumeDown,
        Key::Named(Named::AudioVolumeMute) => AudioVolumeMute,
        Key::Named(Named::MediaPlayPause) => MediaPlayPause,
        Key::Named(Named::MediaTrackNext) => MediaTrackNext,
        Key::Named(Named::MediaTrackPrevious) => MediaTrackPrevious,
        Key::Named(Named::MediaStop) => MediaStop,
        _ => match physical {
            Physical::Code(code) => code,
            _ => return None,
        },
    };
    Some(Action::Change(code, down))
}

#[derive(Default)]
struct Status {
    held: Option<Instant>,
    presses: u32,
    complete: bool,
}
#[derive(Default)]
pub struct State {
    keys: HashMap<Code, Status>,
    last: Option<(Code, bool)>,
    paused: bool,
    manual: [bool; 5],
}
fn label(code: Code) -> String {
    let name = format!("{code:?}");
    if name.starts_with("Numpad") || name.ends_with("Left") || name.ends_with("Right") {
        return name;
    }
    layout()
        .find(|k| k.0 == code)
        .map(|k| k.1.to_owned())
        .unwrap_or(name)
}
impl State {
    pub fn update(&mut self, action: Action) {
        match action {
            Action::Change(code, down) if !self.paused => {
                let s = self.keys.entry(code).or_default();
                if down {
                    if s.held.is_some() {
                        return;
                    }
                    s.held = Some(Instant::now());
                    s.presses = s.presses.saturating_add(1);
                } else if s.held.take().is_some() {
                    s.complete = true;
                }
                self.last = Some((code, down));
            }
            Action::Change(..) => {}
            Action::Focus(focused) => {
                self.paused = !focused;
                if !focused {
                    for s in self.keys.values_mut() {
                        s.held = None;
                    }
                    self.last = None;
                }
            }
            Action::Check(i) => self.manual[i] = !self.manual[i],
            Action::Reset => *self = Self::default(),
        }
    }
    fn strip(&self, keys: &[Cap], p: &ThemePaint, small: bool) -> Item {
        let mut line = Row::new().spacing(3).height(34);
        for &(code, name) in keys {
            let status = self.keys.get(&code);
            let (bg, fg) = match status {
                Some(s) if s.held.is_some() => (Color::from_rgb8(255, 187, 71), Color::BLACK),
                Some(s) if s.complete => (Color::from_rgb8(12, 119, 99), Color::WHITE),
                Some(_) => (Color::from_rgb8(74, 98, 165), Color::WHITE),
                None => (p.card, p.text_strong),
            };
            let w = match code {
                Space => 50,
                Backspace | Enter | ShiftLeft | ShiftRight => 20,
                Tab | CapsLock | Backslash | MediaPlayPause => 15,
                Numpad0 => 20,
                _ => 10,
            };
            let border = p.card_stroke;
            line = line.push(
                container(
                    text(name)
                        .size(if small { 11 } else { 12 })
                        .color(fg)
                        .font(bold()),
                )
                .center_x(Length::FillPortion(w))
                .center_y(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(bg.into()),
                    border: Border {
                        radius: 5.into(),
                        color: border,
                        width: 1.,
                    },
                    ..Default::default()
                }),
            );
        }
        if keys.is_empty() {
            return container(iced::widget::Space::new()).height(34).into();
        }
        line.width(Length::Fill).into()
    }
    pub fn view(&self, dark: bool, narrow: bool) -> Item {
        let p = ThemePaint::get(dark);
        let mut held = Vec::new();
        for (&code, s) in &self.keys {
            if let Some(t) = s.held {
                held.push(format!("{} ({}s)", label(code), t.elapsed().as_secs()));
            }
        }
        held.sort();
        let done = layout()
            .filter(|(code, _)| self.keys.get(code).is_some_and(|s| s.complete))
            .count();
        let last = match self.last {
            Some((code, down)) => format!(
                "{}  ·  {}  ·  {} presses",
                label(code),
                if down { "Down" } else { "Up" },
                self.keys[&code].presses
            ),
            None if self.paused => "Paused  ·  Click this window to resume".into(),
            None => "Press and release a key to begin".into(),
        };
        let mut body=column![
            row![text(last).size(17).font(bold()).width(Length::Fill),
                text(format!("{done} / {} verified",layout().count())).size(14),
                button(text("Reset").size(14)).style(theme::btn_secondary).on_press(Action::Reset)
            ].spacing(12).align_y(Alignment::Center),
            text(if held.is_empty(){"No keys held".into()}else{format!("Held   {}",held.join("   ·   "))}).size(14).font(bold()),
            text("Amber = held     Green = pressed and released     Blue = incomplete     Gray = untested").size(13).color(p.text_muted),
            text("Media and volume roller").size(15).font(bold()),
        ].spacing(10);
        if narrow {
            body = body
                .push(self.strip(&MEDIA[..4], &p, false))
                .push(self.strip(&MEDIA[4..], &p, false));
        } else {
            body = body.push(self.strip(MEDIA, &p, false));
        }
        let group = |rows: &[&[Cap]], weight: u16| {
            let mut block = Column::new().spacing(4).width(Length::FillPortion(weight));
            for line in rows {
                block = block.push(self.strip(line, &p, narrow));
            }
            block
        };
        let side = row![group(NAV, 3), group(PAD, 4)]
            .spacing(10)
            .width(Length::FillPortion(7));
        body = body.push(
            text("Full-size keyboard  ·  US layout")
                .size(15)
                .font(bold()),
        );
        if narrow {
            body = body.push(group(MAIN, 15)).push(side);
        } else {
            body = body.push(row![group(MAIN, 15), side].spacing(10));
        }
        let mut checks = Row::new().spacing(6);
        for (i, name) in MANUAL.iter().enumerate() {
            let ok = self.manual[i];
            checks = checks.push(
                button(
                    text(if ok {
                        format!("✓ {name}")
                    } else {
                        name.to_string()
                    })
                    .size(13),
                )
                .style(if ok {
                    theme::btn_primary
                } else {
                    theme::btn_secondary
                })
                .on_press(Action::Check(i)),
            );
        }
        body.push(text("K70 onboard controls  ·  Manual checks").size(15).font(bold()))
            .push(text("Check the indicator or effect on your keyboard, then click each working control below. Skip controls your model lacks.").size(13).color(p.text_muted))
            .push(checks.wrap())
            .push(text("Keep this window focused. Windows shortcuts and media actions still work. Windows or iCUE may intercept keys, so missing events alone do not prove a fault. Results clear when you leave this page.").size(13).color(p.text_muted)).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_size_layout() {
        let codes = layout()
            .map(|c| c.0)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(codes.len(), 111);
        assert_eq!(layout().count(), codes.len());
        let mut s = State::default();
        for key in codes {
            s.update(Action::Change(key, true));
            s.update(Action::Change(key, true));
            s.update(Action::Change(key, false));
            assert_eq!(s.keys[&key].presses, 1);
            assert!(s.keys[&key].complete);
        }
        let _ = s.view(true, false);
        let _ = s.view(false, true);
    }
    #[test]
    fn media_events_and_auto_repeat() {
        use iced::keyboard::{Location, Modifiers};
        for (named, expected) in [
            (Named::MediaTrackPrevious, MediaTrackPrevious),
            (Named::MediaPlayPause, MediaPlayPause),
            (Named::MediaTrackNext, MediaTrackNext),
            (Named::MediaStop, MediaStop),
            (Named::AudioVolumeMute, AudioVolumeMute),
            (Named::AudioVolumeDown, AudioVolumeDown),
            (Named::AudioVolumeUp, AudioVolumeUp),
        ] {
            let press = |repeat| {
                iced::Event::Keyboard(KeyEvent::KeyPressed {
                    key: Key::Named(named),
                    modified_key: Key::Named(named),
                    physical_key: Physical::Code(KeyA),
                    location: Location::Standard,
                    modifiers: Modifiers::default(),
                    text: None,
                    repeat,
                })
            };
            assert!(matches!(input(press(false)), Some(Action::Change(c,true)) if c == expected));
            assert!(input(press(true)).is_none());
        }
    }
    #[test]
    fn focus_and_reset() {
        let mut s = State::default();
        s.update(Action::Change(ControlRight, true));
        s.update(Action::Change(NumpadEnter, true));
        assert_eq!(s.keys.values().filter(|k| k.held.is_some()).count(), 2);
        s.update(Action::Focus(false));
        s.update(Action::Change(KeyA, true));
        assert_eq!(s.keys.len(), 2);
        assert!(s.keys.values().all(|k| k.held.is_none() && !k.complete));
        s.update(Action::Focus(true));
        s.update(Action::Change(PrintScreen, false));
        assert!(!s.keys[&PrintScreen].complete);
        s.update(Action::Check(0));
        s.update(Action::Reset);
        assert!(s.keys.is_empty() && !s.manual[0]);
    }
}
