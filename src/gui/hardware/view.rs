use super::*;
mod explorer;
use crate::gui::{
    navigation::bold,
    theme::{self, ThemePaint},
};
use iced::{
    widget::{button, column, container, row, rule, text, Column, Row, Space},
    Alignment, Color, Element, Length,
};

type Item = Element<'static, Action>;
type Body = Column<'static, Action>;
const TEAL: Color = Color::from_rgb8(20, 176, 149);
const BLUE: Color = Color::from_rgb8(84, 137, 214);
const GOLD: Color = Color::from_rgb8(222, 148, 50);
fn select(label: &'static str, active: bool, msg: Action) -> Item {
    button(text(label).size(14))
        .padding([8, 13])
        .style(if active {
            theme::btn_primary
        } else {
            theme::btn_secondary
        })
        .on_press(msg)
        .into()
}
fn card(p: &ThemePaint, body: Body) -> Item {
    let (fill, border) = (p.card, p.card_stroke);
    container(body.spacing(10).width(Length::Fill))
        .padding(16)
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(fill.into()),
            border: iced::Border {
                radius: 12.into(),
                width: 1.,
                color: border,
            },
            ..Default::default()
        })
        .into()
}
fn value(v: Option<f64>, unit: &str) -> String {
    v.map(|v| format!("{v:.1}{unit}"))
        .unwrap_or_else(|| "Unavailable".into())
}
fn detail(label: &'static str, v: String, p: &ThemePaint) -> Item {
    row![
        text(label).size(14).color(p.text_muted).width(Length::Fill),
        text(v).size(14).font(bold())
    ]
    .spacing(10)
    .into()
}
fn meter(v: f64, color: Color, p: &ThemePaint) -> Item {
    let full = (v.clamp(0., 100.) * 10.).round() as u16;
    let mut bar = Row::new().height(7).width(Length::Fill);
    for (size, c) in [(full, color), (1000 - full, p.track)] {
        if size > 0 {
            bar = bar.push(
                container(Space::new())
                    .width(Length::FillPortion(size))
                    .height(7)
                    .style(move |_| container::Style::from(c)),
            )
        }
    }
    bar.into()
}
fn graph(series: impl Iterator<Item = Option<f64>>, unit: &str, c: Color, p: &ThemePaint) -> Item {
    scaled_graph(series, unit, c, p, 100.)
}
fn scaled_graph(
    series: impl Iterator<Item = Option<f64>>,
    unit: &str,
    c: Color,
    p: &ThemePaint,
    ceiling: f64,
) -> Item {
    let data: Vec<_> = series.collect();
    let mut bars = Row::new().spacing(2).height(68).width(Length::Fill);
    let mut peak = f64::NEG_INFINITY;
    let mut sum = 0.;
    let mut count = 0;
    for y in std::iter::repeat_n(None, 60 - data.len()).chain(data) {
        let mut bar = column![Space::new().height(Length::Fill)]
            .height(68)
            .width(Length::Fill);
        if let Some(y) = y {
            peak = peak.max(y);
            sum += y;
            count += 1;
            bar = bar.push(
                container(Space::new())
                    .height(((y / ceiling) as f32 * 67.).clamp(1., 68.))
                    .width(Length::Fill)
                    .style(move |_| container::Style::from(c)),
            );
        }
        bars = bars.push(bar);
    }
    let track = p.track;
    let stats = if count == 0 {
        "Waiting for samples".into()
    } else {
        format!(
            "Last {count} samples   ·   Average {:.1}{unit}   ·   Peak {peak:.1}{unit}",
            sum / count as f64
        )
    };
    column![
        container(bars).style(move |_| container::Style::from(track)),
        text(stats).size(13).color(p.text_muted)
    ]
    .spacing(6)
    .into()
}
fn storage(pair: Option<(u64, u64)>, div: f64, unit: &str) -> String {
    pair.map(|(used, total)| {
        format!(
            "{:.1} / {:.1} {unit}",
            used as f64 / div,
            total as f64 / div
        )
    })
    .unwrap_or_else(|| "Unavailable".into())
}
fn label(d: &Drive) -> String {
    format!("Disk {}   {}   {}", d.number, d.letters, d.model)
}
fn summary_line(name: String, v: Option<f64>, unit: &str, color: Color, p: &ThemePaint) -> Item {
    let mut body = column![row![
        text(name).size(15).font(bold()).width(Length::Fill),
        text(value(v, unit)).size(16).font(bold())
    ]
    .spacing(8)]
    .spacing(6);
    if let Some(v) = v {
        body = body.push(meter(v, color, p))
    }
    body.into()
}
fn cpu_tip(p: &ThemePaint) -> Item {
    text("CPU temperature needs a package or die sensor from LibreHardwareMonitor. Start it as administrator, then select Rescan.").size(13).color(p.text_muted).into()
}
const GIB: f64 = 1073741824.;
fn memory_percent(pair: Option<(u64, u64)>) -> Option<f64> {
    pair.filter(|&(used, total)| total > 0 && used <= total)
        .map(|(used, total)| 100. * used as f64 / total as f64)
}

#[test]
fn memory_readings() {
    assert_eq!(memory_percent(Some((3, 4))), Some(75.));
    assert_eq!(memory_percent(Some((0, 4))), Some(0.));
    assert_eq!(memory_percent(Some((0, 0))), None);
    assert_eq!(memory_percent(Some((5, 4))), None);
    assert_eq!(memory_percent(None), None);
}

fn memory_panel(
    name: &str,
    current: Option<(u64, u64)>,
    samples: impl Iterator<Item = Option<(u64, u64)>>,
    color: Color,
    p: &ThemePaint,
) -> Item {
    let free = current
        .and_then(|(used, total)| total.checked_sub(used))
        .map(|n| n as f64 / GIB);
    card(
        p,
        column![
            summary_line(name.into(), memory_percent(current), "%", color, p),
            detail("Used / total", storage(current, GIB, "GiB"), p),
            detail("Available", value(free, " GiB"), p),
            graph(samples.map(memory_percent), "%", color, p)
        ],
    )
}

fn transfer_size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1e9)
    } else {
        format!("{:.2} MB", bytes as f64 / 1e6)
    }
}

impl State {
    fn ai_dashboard(&self, s: &Snapshot, p: &ThemePaint, compact: bool) -> Body {
        let mut body=column![
            text("AI workloads").size(21).font(bold()),
            text("System-wide activity across all apps. Select Rescan before loading a model to reset drive totals and graphs.").size(14).color(p.text_muted)
        ].spacing(12);
        let ram = memory_panel(
            "System RAM",
            s.ram,
            self.history.iter().map(|v| v.ram),
            TEAL,
            p,
        );
        let mut vram = column![].spacing(10);
        if s.gpus.is_empty() {
            vram = vram.push(card(
                p,
                column![
                    text("GPU VRAM").font(bold()),
                    text("No NVIDIA GPU reporting through NVML.").size(14)
                ],
            ));
        }
        let mut compute = column![summary_line("CPU usage".into(), s.cpu_load, "%", TEAL, p)];
        for (i, g) in s.gpus.iter().enumerate() {
            vram = vram.push(memory_panel(
                &format!("GPU {i} VRAM"),
                g.memory,
                self.history.iter().map(|v| {
                    v.gpus
                        .get(i)
                        .filter(|d| d.name == g.name)
                        .and_then(|d| d.memory)
                }),
                BLUE,
                p,
            ));
            compute = compute.push(summary_line(
                format!("GPU {i}  ·  {}", g.name),
                g.usage,
                "%",
                BLUE,
                p,
            ));
        }
        if compact {
            body = body.push(vram).push(ram);
        } else {
            body = body.push(row![vram.width(Length::Fill), ram].spacing(12));
        }
        body = body.push(card(p, compute));
        let mut disks = column![text("Drive activity").size(17).font(bold())];
        if s.drives.is_empty() {
            disks =
                disks.push(text("No accessible drives. Run as administrator and rescan.").size(14));
        }
        for (i, d) in s.drives.iter().enumerate() {
            disks = disks.push(rule::horizontal(1)).push(
                text(format!("{}   ·   {}", label(d), d.kind))
                    .size(14)
                    .font(bold()),
            );
            if let Some(r) = &d.rates {
                let history = self
                    .history
                    .iter()
                    .map(|sample| sample.drives.get(i).and_then(|d| d.rates.as_ref()));
                let ceiling = history
                    .clone()
                    .flatten()
                    .map(|r| r.read.max(r.write))
                    .fold(1., f64::max);
                let io = |title: &'static str,
                          speed: f64,
                          bytes: u64,
                          c: Color,
                          metric: fn(&disk::Rates) -> f64| {
                    column![
                        text(title).size(14).color(p.text_muted),
                        text(format!("{speed:.2} MB/s")).size(18).font(bold()),
                        text(format!("{} since scan", transfer_size(bytes)))
                            .size(13)
                            .color(p.text_muted),
                        scaled_graph(
                            history.clone().map(|r| r.map(metric)),
                            " MB/s",
                            c,
                            p,
                            ceiling
                        )
                    ]
                    .spacing(4)
                    .width(Length::Fill)
                };
                let read = io("Read", r.read, r.transferred[0], BLUE, |r| r.read);
                let write = io("Write", r.write, r.transferred[1], GOLD, |r| r.write);
                disks = if compact {
                    disks.push(read).push(write)
                } else {
                    disks.push(row![read, write].spacing(18))
                };
            } else {
                disks = disks.push(
                    text(if self.history.len() == 1 {
                        "Sampling drive activity…"
                    } else {
                        "Drive counters unavailable"
                    })
                    .size(14)
                    .color(p.text_muted),
                );
            }
        }
        body.push(card(p, disks))
    }
    pub fn view(&self, dark: bool, compact: bool) -> Item {
        let p = ThemePaint::get(dark);
        let mut tabs = Row::new().spacing(7);
        for (label, tab) in [
            ("Summary", Tab::Summary),
            ("AI", Tab::Ai),
            ("CPU", Tab::Cpu),
            ("GPU", Tab::Gpu),
            ("HDD / SSD", Tab::Drives),
        ] {
            tabs = tabs.push(select(label, self.tab == tab, Action::Tab(tab)));
        }
        let mut body = column![tabs.wrap()].spacing(14);
        if self.tab == Tab::Drives {
            if let Some(panel) = explorer::panel(&self.space, &p) {
                return body.push(panel).into();
            }
            if self.history.is_empty() {
                body = body.push(explorer::launcher("", &p));
            }
        }
        let Some(s) = self.history.back() else {
            return body
                .push(text(if self.stopped {
                    "Hardware scan stopped."
                } else {
                    "Reading hardware counters…"
                }))
                .push(select("Rescan", false, Action::Refresh))
                .into();
        };
        let status = if self.stopped {
            "Stopped"
        } else if self.paused {
            "Paused"
        } else {
            "Live"
        };
        body = body.push(
            row![
                text(format!(
                    "{status}   ·   {}",
                    s.stamp.get(11..).unwrap_or(&s.stamp)
                ))
                .size(14)
                .color(p.text_muted)
                .width(Length::Fill),
                select(
                    if self.paused { "Resume" } else { "Pause" },
                    false,
                    Action::Pause
                ),
                select("Rescan", false, Action::Refresh)
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
        match self.tab {
            Tab::Ai => body = body.push(self.ai_dashboard(s, &p, compact)),
            Tab::Summary => {
                let mut filters = Row::new().spacing(7);
                for (title, m) in [
                    ("Usage", Metric::Usage),
                    ("Temperatures", Metric::Temperature),
                    ("Disk space", Metric::Space),
                ] {
                    filters = filters.push(select(title, self.metric == m, Action::Metric(m)));
                }
                let mut summary = column![filters.wrap(), rule::horizontal(1)];
                let heat = self.metric == Metric::Temperature;
                if self.metric != Metric::Space {
                    let unit = if heat { " °C" } else { "%" };
                    summary = summary.push(summary_line(
                        format!("CPU   ·   {}", s.cpu_name),
                        if heat { s.cpu_temp } else { s.cpu_load },
                        unit,
                        TEAL,
                        &p,
                    ));
                    if heat && s.cpu_temp.is_none() {
                        summary = summary.push(cpu_tip(&p));
                    }
                    for g in &s.gpus {
                        summary = summary.push(summary_line(
                            format!("GPU   ·   {}", g.name),
                            if heat { g.temp.map(f64::from) } else { g.usage },
                            unit,
                            BLUE,
                            &p,
                        ));
                    }
                    if s.gpus.is_empty() {
                        summary =
                            summary.push(text("No GPU reporting through NVIDIA NVML.").size(14))
                    }
                }
                for d in &s.drives {
                    let (v, unit) = match self.metric {
                        Metric::Temperature => (d.health.temp.map(f64::from), " °C"),
                        Metric::Usage => (d.rates.as_ref().map(|r| r.active), "%"),
                        Metric::Space => (
                            d.space
                                .map(|(used, total)| 100. * used as f64 / total as f64),
                            "%",
                        ),
                    };
                    summary = summary.push(summary_line(label(d), v, unit, GOLD, &p));
                    if self.metric == Metric::Space {
                        summary =
                            summary.push(detail("Used / total", storage(d.space, 1e9, "GB"), &p))
                    } else if self.metric == Metric::Usage {
                        if let Some(r) = &d.rates {
                            summary = summary.push(
                                text(format!(
                                    "Read {:.2} MB/s    ·    Write {:.2} MB/s",
                                    r.read, r.write
                                ))
                                .size(13)
                                .color(p.text_muted),
                            );
                        }
                    }
                }
                if s.drives.is_empty() {
                    summary = summary.push(
                        text("No physical drives accessible. Try running as administrator.")
                            .size(14),
                    )
                }
                body=body.push(card(&p,summary)).push(text(match self.metric{
                    Metric::Usage=>"Usage samples every second. Disk usage measures active time. Select Disk space for stored data.",
                    Metric::Temperature=>"Temperatures in °C. GPU updates every second, CPU about every two seconds and drives every ten seconds.",
                    Metric::Space=>"Space on mounted drive letters, updated every five seconds. Rescan after connecting or removing a drive."
                }).size(13).color(p.text_muted));
            }
            Tab::Cpu => {
                let mut cpu = column![
                    text(s.cpu_name.clone()).font(bold()).size(18),
                    detail(
                        "Logical processors",
                        thread::available_parallelism()
                            .map(|v| v.to_string())
                            .unwrap_or_default(),
                        &p
                    ),
                    detail(
                        "Windows clock estimate",
                        s.clocks
                            .map(|(mhz, _)| format!("{mhz} MHz"))
                            .unwrap_or_else(|| "Unavailable".into()),
                        &p
                    ),
                    detail(
                        "Nominal frequency",
                        s.clocks
                            .map(|(_, mhz)| format!("{mhz} MHz"))
                            .unwrap_or_else(|| "Unavailable".into()),
                        &p
                    ),
                    summary_line("CPU usage".into(), s.cpu_load, "%", TEAL, &p),
                    graph(self.history.iter().map(|v| v.cpu_load), "%", TEAL, &p),
                    rule::horizontal(1),
                    detail("Package temperature", value(s.cpu_temp, " °C"), &p)
                ];
                cpu = cpu.push(if s.cpu_temp.is_some() {
                    graph(self.history.iter().map(|v| v.cpu_temp), " °C", GOLD, &p)
                } else {
                    cpu_tip(&p)
                });
                body = body.push(card(&p, cpu));
            }
            Tab::Gpu => {
                if s.gpus.is_empty() {
                    body=body.push(text("No NVIDIA GPU available through NVML. Check the display driver and rescan."));
                }
                for (i, g) in s.gpus.iter().enumerate() {
                    let gpu = column![
                        text(g.name.clone()).size(18).font(bold()),
                        summary_line("GPU usage".into(), g.usage, "%", BLUE, &p),
                        graph(
                            self.history
                                .iter()
                                .map(|v| v.gpus.get(i).and_then(|device| device.usage)),
                            "%",
                            BLUE,
                            &p
                        ),
                        detail("Temperature", value(g.temp.map(f64::from), " °C"), &p),
                        detail("Video memory", storage(g.memory, 1073741824., "GiB"), &p),
                        detail("Power", value(g.watts, " W"), &p),
                        detail("Graphics clock", value(g.clock.map(f64::from), " MHz"), &p),
                        detail("Fan speed", value(g.fan.map(f64::from), "%"), &p)
                    ];
                    body = body.push(card(&p, gpu));
                }
            }
            Tab::Drives => {
                if s.drives.is_empty() {
                    body = body.push(text(
                        "No accessible drives. Restart as administrator and rescan.",
                    ));
                }
                let i = self.selected_drive.min(s.drives.len().saturating_sub(1));
                if s.drives.len() > 1 {
                    let mut buttons = Row::new().spacing(6);
                    for (idx, drive) in s.drives.iter().enumerate() {
                        buttons = buttons.push(
                            button(
                                text(format!("Disk {}  {}", drive.number, drive.letters)).size(14),
                            )
                            .padding([8, 12])
                            .style(if idx == i {
                                theme::btn_primary
                            } else {
                                theme::btn_secondary
                            })
                            .on_press(Action::Drive(idx)),
                        );
                    }
                    body = body.push(buttons.wrap());
                }
                body = body.push(explorer::launcher(
                    s.drives.get(i).map_or("", |d| d.letters.as_str()), &p,
                ));
                if let Some(d) = s.drives.get(i) {
                    let h = &d.health;
                    let rates = d.rates.as_ref();
                    let mut drive = column![
                        text(label(d)).size(17).font(bold()),
                        detail(
                            "Physical capacity",
                            format!(
                                "{}   ·   {}",
                                d.kind,
                                value(d.capacity.map(|v| v as f64 / 1e9), " GB")
                            ),
                            &p
                        ),
                        detail("Volume usage", storage(d.space, 1e9, "GB"), &p),
                        summary_line("Active time".into(), rates.map(|r| r.active), "%", GOLD, &p),
                        graph(
                            self.history.iter().map(|s| s
                                .drives
                                .get(i)
                                .and_then(|d| d.rates.as_ref().map(|r| r.active))),
                            "%",
                            GOLD,
                            &p
                        ),
                        detail(
                            "Read / write",
                            rates
                                .map(|r| format!("{:.2} / {:.2} MB/s", r.read, r.write))
                                .unwrap_or_else(|| "Sampling…".into()),
                            &p
                        ),
                        detail(
                            "Queued requests",
                            rates
                                .map(|r| r.queue.to_string())
                                .unwrap_or_else(|| "—".into()),
                            &p
                        ),
                        rule::horizontal(1),
                        detail("Temperature", value(h.temp.map(f64::from), " °C"), &p),
                        detail(
                            "SMART status",
                            match h.warning {
                                None => "Unavailable".into(),
                                Some(0) => "No warning reported".into(),
                                Some(code) => format!("Warning 0x{code:02X}"),
                            },
                            &p
                        ),
                        detail(
                            "Power-on hours",
                            h.hours
                                .map(|v| v.to_string())
                                .unwrap_or_else(|| "Unavailable".into()),
                            &p
                        ),
                    ];
                    if let Some(w) = h.wear {
                        drive = drive.push(detail("Drive-reported wear", format!("{w}% used"), &p))
                    }
                    drive = drive.push(detail(
                        "Lifetime writes",
                        h.written_tb
                            .map(|n| format!("{n:.3} TB"))
                            .unwrap_or_else(|| "Unavailable".into()),
                        &p,
                    ));
                    if let Some(rating) = d.rating {
                        drive =
                            drive.push(detail("Rated endurance", format!("{rating:.0} TBW"), &p));
                        if let Some(tb) = h.written_tb {
                            let used = tb / rating * 100.;
                            drive=drive.push(summary_line("Rated writes used".into(),Some(used),"%",TEAL,&p))
                            .push(text(format!("{:.2} TB left to the rating. TBW measures write endurance and cannot predict a failure date.",(rating-tb).max(0.))).size(13).color(p.text_muted));
                        }
                    } else {
                        drive = drive.push(
                            text("No verified TBW rating for this model.")
                                .size(13)
                                .color(p.text_muted),
                        );
                    }
                    body = body.push(card(&p, drive));
                }
            }
        }
        body.into()
    }
}
