use iced::widget::{
    button, column, container, row, text, text_input, Space,
};
use iced::{Alignment, Color, Element, Length, Subscription, Task};

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use larva_php_panel::modules::package_manager;

// LarvaPHP brand colors (mirror the web panel)
const PRIMARY: Color = Color::from_rgb(0.086, 0.466, 1.0);   // #1677ff
const GOLD: Color = Color::from_rgb(0.961, 0.620, 0.043);    // #f59e0b
const VIOLET: Color = Color::from_rgb(0.427, 0.365, 0.965);  // #6d5df6
const BG: Color = Color::from_rgb(0.957, 0.969, 0.984);      // #f4f7fb
const CARD: Color = Color::from_rgb(1.0, 1.0, 1.0);          // #ffffff
const TEXT: Color = Color::from_rgb(0.059, 0.090, 0.165);    // #0f172a
const TEXT_MUTED: Color = Color::from_rgb(0.278, 0.333, 0.416); // #475569
const BORDER: Color = Color::from_rgb(0.886, 0.910, 0.941);  // #e2e8f0
const SUCCESS: Color = Color::from_rgb(0.322, 0.773, 0.102); // #52c41a
const ERROR: Color = Color::from_rgb(0.961, 0.133, 0.176);   // #f5222d

pub fn main() -> iced::Result {
    iced::application(App::title, App::update, App::view)
        .subscription(App::subscription)
        .run_with(App::new)
}

#[derive(Debug, Clone, Default)]
pub struct SiteConfig {
    pub name: String,
    pub root: String,
    pub server_name: String,
    pub port: u16,
    pub aliases: String,
}

#[derive(Debug, Clone)]
enum Message {
    TabChanged(usize),
    NewNameChanged(String),
    NewRootChanged(String),
    AddSite,
    RemoveSite(usize),
    NameChanged(usize, String),
    RootChanged(usize, String),
    ServerNameChanged(usize, String),
    PortChanged(usize, String),
    AliasesChanged(usize, String),
    ToggleSite(usize),
    OpenRoot(usize),
    SaveConfig(usize),
    InstallComponent(String),
    Noop,
    Tick,
}

struct ChildSlot {
    child: Mutex<Option<std::process::Child>>,
    running: Mutex<bool>,
}

struct App {
    sites: Vec<SiteConfig>,
    tabs: Vec<String>,
    active_tab: usize,
    running: HashMap<usize, Arc<ChildSlot>>,
    components: Vec<package_manager::Component>,
    new_name: String,
    new_root: String,
    message: Option<String>,
    message_kind: MessageKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum MessageKind {
    Info,
    Success,
    Error,
}

impl App {
    fn new() -> (Self, Task<Message>) {
        (
            Self {
                sites: vec![SiteConfig {
                    name: "Default".into(),
                    root: "./www".into(),
                    server_name: "localhost".into(),
                    port: 8000,
                    aliases: String::new(),
                }],
                tabs: vec!["Dashboard".into(), "Sites".into(), "Components".into(), "Settings".into()],
                active_tab: 0,
                running: HashMap::new(),
                components: Vec::new(),
                new_name: String::new(),
                new_root: String::new(),
                message: None,
                message_kind: MessageKind::Info,
            },
            Task::none(),
        )
    }

    fn title(&self) -> String {
        "LarvaPHP Desktop".into()
    }

    fn subscription(&self) -> Subscription<Message> {
        iced::time::every(std::time::Duration::from_millis(500)).map(|_| Message::Tick)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::TabChanged(i) => {
                self.active_tab = i;
                self.message = None;
                if i == 2 {
                    self.components = package_manager::components();
                }
            }
            Message::NewNameChanged(v) => self.new_name = v,
            Message::NewRootChanged(v) => self.new_root = v,
            Message::AddSite => {
                if self.new_name.trim().is_empty() {
                    self.set_message("Tên site bắt buộc", MessageKind::Error);
                } else {
                    self.sites.push(SiteConfig {
                        name: self.new_name.trim().to_string(),
                        root: if self.new_root.trim().is_empty() {
                            "./www".into()
                        } else {
                            self.new_root.trim().to_string()
                        },
                        server_name: "localhost".into(),
                        port: 8000,
                        aliases: String::new(),
                    });
                    self.new_name.clear();
                    self.new_root.clear();
                    self.set_message("Đã thêm site", MessageKind::Success);
                }
            }
            Message::RemoveSite(idx) => {
                if idx < self.sites.len() {
                    self.stop_child(idx);
                    self.sites.remove(idx);
                    let mut new_map = HashMap::new();
                    for (k, v) in self.running.drain() {
                        let nk = if k > idx { k - 1 } else { k };
                        new_map.insert(nk, v);
                    }
                    self.running = new_map;
                    if self.active_tab >= self.sites.len() && self.active_tab > 0 {
                        self.active_tab = self.active_tab - 1;
                    }
                    self.set_message("Đã xóa site", MessageKind::Success);
                }
            }
            Message::NameChanged(idx, v) => {
                if idx < self.sites.len() {
                    self.sites[idx].name = v;
                }
            }
            Message::RootChanged(idx, v) => {
                if idx < self.sites.len() {
                    self.sites[idx].root = v;
                }
            }
            Message::ServerNameChanged(idx, v) => {
                if idx < self.sites.len() {
                    self.sites[idx].server_name = v;
                }
            }
            Message::PortChanged(idx, v) => {
                if idx < self.sites.len() {
                    self.sites[idx].port = v.trim().parse().unwrap_or(8000);
                }
            }
            Message::AliasesChanged(idx, v) => {
                if idx < self.sites.len() {
                    self.sites[idx].aliases = v;
                }
            }
            Message::ToggleSite(idx) => {
                if idx < self.sites.len() {
                    if self.is_running(idx) {
                        self.stop_child(idx);
                    } else {
                        match start_server(&self.sites[idx]) {
                            Ok(child) => {
                                self.running.insert(
                                    idx,
                                    Arc::new(ChildSlot {
                                        child: Mutex::new(Some(child)),
                                        running: Mutex::new(true),
                                    }),
                                );
                                self.set_message(
                                    format!("Đã khởi động {}", self.sites[idx].name),
                                    MessageKind::Success,
                                );
                            }
                            Err(e) => self.set_message(
                                format!("Khởi động thất bại: {}", e),
                                MessageKind::Error,
                            ),
                        }
                    }
                }
            }
            Message::OpenRoot(idx) => {
                if idx < self.sites.len() {
                    let root = &self.sites[idx].root;
                    let _ = open_path(root);
                    self.set_message(format!("Mở {}", root), MessageKind::Info);
                }
            }
            Message::SaveConfig(idx) => {
                if idx < self.sites.len() {
                    self.set_message(
                        format!("Đã lưu config {}", self.sites[idx].name),
                        MessageKind::Success,
                    );
                }
            }
            Message::InstallComponent(key) => {
                match package_manager::install_component(&key) {
                    Ok(msg) => self.set_message(msg, MessageKind::Success),
                    Err(e) => self.set_message(e, MessageKind::Error),
                }
            }
            Message::Noop => {}
            Message::Tick => {
                let mut dead = Vec::new();
                for (&idx, slot) in self.running.iter() {
                    if let Ok(mut guard) = slot.child.lock() {
                        if let Some(child) = guard.as_mut() {
                            if child.try_wait().unwrap_or(None).is_some() {
                                dead.push(idx);
                            }
                        }
                    }
                    if let Ok(mut run) = slot.running.lock() {
                        if dead.contains(&idx) {
                            *run = false;
                        }
                    }
                }
                for idx in dead {
                    if let Some(slot) = self.running.get(&idx) {
                        if let Ok(mut guard) = slot.child.lock() {
                            *guard = None;
                        }
                    }
                    if idx < self.sites.len() {
                        self.set_message(
                            format!("{} đã dừng", self.sites[idx].name),
                            MessageKind::Info,
                        );
                    }
                }
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let sidebar = self.sidebar();
        let topbar = self.topbar();
        let main_content = self.main_content();

        container(
            column![row![sidebar, column![topbar, main_content].spacing(0)].spacing(0)]
                .spacing(0)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let nav_items = [("Dashboard", 0), ("Sites", 1), ("Components", 2), ("Settings", 3)];

        let items: Vec<Element<'_, Message>> = nav_items
            .iter()
            .map(|(label, idx)| {
                let active = self.active_tab == *idx;
                let btn = button(
                    row![
                        text(if active { "▪" } else { " " }).size(14),
                        text(*label).size(14),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding(14)
                .width(Length::Fill)
                .on_press(Message::TabChanged(*idx));

                container(btn)
                    .padding([0, 16])
                    .width(Length::Fill)
                    .into()
            })
            .collect();

        let brand = container(
            column![
                text("LarvaPHP")
                    .size(20)
                    .style(move |_| text_style(TEXT)),
                text("Desktop")
                    .size(12)
                    .style(move |_| text_style(TEXT_MUTED)),
            ]
            .spacing(2)
            .align_x(Alignment::Center),
        )
        .padding(24)
        .width(Length::Fill);

        container(
            column![
                brand,
                Space::with_height(Length::Fixed(16.0)),
                column(items).spacing(4),
                Space::with_height(Length::Fill),
                text("v1.15.0").size(11).style(move |_| text_style(TEXT_MUTED)),
            ]
            .spacing(0)
            .width(Length::Fill),
        )
        .width(Length::Fixed(248.0))
        .height(Length::Fill)
        .padding(12)
        .into()
    }

    fn topbar(&self) -> Element<'_, Message> {
        container(
            row![
                text("LarvaPHP Panel")
                    .size(16)
                    .style(move |_| text_style(TEXT)),
                Space::with_width(Length::Fill),
                row![
                    text_input("Tìm site...", "")
                        .padding(8)
                        .width(Length::Fixed(220.0)),
                    button("Cài đặt PHP").on_press(Message::Noop),
                    button("Cài đặt").on_press(Message::Noop),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(16)
            .align_y(Alignment::Center),
        )
        .padding([16, 24])
        .width(Length::Fill)
        .height(Length::Fixed(68.0))
        .into()
    }

    fn main_content(&self) -> Element<'_, Message> {
        match self.active_tab {
            0 => self.dashboard_view(),
            1 => self.sites_view(),
            2 => self.components_view(),
            _ => self.settings_view(),
        }
    }

    fn dashboard_view(&self) -> Element<'_, Message> {
        let total = self.sites.len();
        let running = self
            .running
            .values()
            .filter(|s| s.running.lock().ok().map(|g| *g).unwrap_or(false))
            .count();
        let stopped = total - running;

        let total_stat = container(
            column![
                text("Tổng site").size(12).style(move |_| text_style(TEXT_MUTED)),
                text(total.to_string()).size(24).style(move |_| text_style(TEXT)),
            ]
            .spacing(4),
        )
        .padding(20)
        .width(Length::FillPortion(1));
        let running_stat = container(
            column![
                text("Đang chạy").size(12).style(move |_| text_style(TEXT_MUTED)),
                text(running.to_string()).size(24).style(move |_| text_style(SUCCESS)),
            ]
            .spacing(4),
        )
        .padding(20)
        .width(Length::FillPortion(1));
        let stopped_stat = container(
            column![
                text("Đã dừng").size(12).style(move |_| text_style(TEXT_MUTED)),
                text(stopped.to_string()).size(24).style(move |_| text_style(TEXT_MUTED)),
            ]
            .spacing(4),
        )
        .padding(20)
        .width(Length::FillPortion(1));

        let stats = row![total_stat, running_stat, stopped_stat].spacing(16);

        let quick = container(
            column![
                text("Thao tác nhanh")
                    .size(16)
                    .style(move |_| text_style(TEXT)),
                Space::with_height(Length::Fixed(12.0)),
                row![
                    button("Thêm site")
                        .on_press(Message::TabChanged(1))
                        .padding([10, 16]),
                    button("Cài đặt PHP").padding([10, 16]),
                    button("Mở thư mục www")
                        .on_press(Message::Noop)
                        .padding([10, 16]),
                ]
                .spacing(12),
            ]
            .spacing(0),
        )
        .padding(24)
        .width(Length::Fill);

        container(
            column![
                text("Tổng quan")
                    .size(20)
                    .style(move |_| text_style(TEXT)),
                Space::with_height(Length::Fixed(16.0)),
                stats,
                Space::with_height(Length::Fixed(24.0)),
                quick,
            ]
            .spacing(0),
        )
        .padding(24)
        .width(Length::Fill)
        .into()
    }

    fn sites_view(&self) -> Element<'_, Message> {
        let header = row![
            text("Danh sách site")
                .size(20)
                .style(move |_| text_style(TEXT)),
            Space::with_width(Length::Fill),
            row![
                text_input("Tên site mới", &self.new_name)
                    .on_input(|v| Message::NewNameChanged(v))
                    .padding(8)
                    .width(Length::Fixed(160.0)),
                text_input("Thư mục gốc", &self.new_root)
                    .on_input(|v| Message::NewRootChanged(v))
                    .padding(8)
                    .width(Length::Fixed(180.0)),
                button("Thêm")
                    .on_press(Message::AddSite)
                    .padding([8, 16]),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(16)
        .align_y(Alignment::Center);

        let list = container(
            column(
                self.sites
                    .iter()
                    .enumerate()
                    .map(|(i, site)| self.site_card(i, site))
                    .collect::<Vec<_>>(),
            )
            .spacing(12),
        )
        .padding(0)
        .width(Length::Fill);

        let toast = if let Some(msg) = &self.message {
            let color = match self.message_kind {
                MessageKind::Success => SUCCESS,
                MessageKind::Error => ERROR,
                MessageKind::Info => TEXT_MUTED,
            };
            container(text(msg).size(13).style(move |_| text_style(color)))
                .padding([10, 14])
                .width(Length::Fill)
        } else {
            container(text("").size(13))
        };

        container(
            column![
                header,
                Space::with_height(Length::Fixed(16.0)),
                list,
                toast,
            ]
            .spacing(0),
        )
        .padding(24)
        .width(Length::Fill)
        .into()
    }

    fn site_card(&self, idx: usize, site: &SiteConfig) -> Element<'_, Message> {
        let running = self.is_running(idx);
        let status_color = if running { SUCCESS } else { ERROR };
        let status_text = if running { "Đang chạy" } else { "Đã dừng" };

        let name_in = text_input("", &site.name)
            .on_input(move |v| Message::NameChanged(idx, v))
            .padding(6)
            .width(Length::FillPortion(1));
        let root_in = text_input("", &site.root)
            .on_input(move |v| Message::RootChanged(idx, v))
            .padding(6)
            .width(Length::FillPortion(2));
        let server_in = text_input("", &site.server_name)
            .on_input(move |v| Message::ServerNameChanged(idx, v))
            .padding(6)
            .width(Length::FillPortion(1));
        let port_in = text_input("", &site.port.to_string())
            .on_input(move |v| Message::PortChanged(idx, v))
            .padding(6)
            .width(Length::FillPortion(1));
        let alias_in = text_input("", &site.aliases)
            .on_input(move |v| Message::AliasesChanged(idx, v))
            .padding(6)
            .width(Length::FillPortion(1));

        let toggle_label = if running { "Dừng" } else { "Khởi động" };
        let toggle = button(toggle_label)
            .on_press(Message::ToggleSite(idx))
            .padding([6, 14]);
        let open = button("Mở thư mục")
            .on_press(Message::OpenRoot(idx))
            .padding([6, 14]);
        let save = button("Lưu config")
            .on_press(Message::SaveConfig(idx))
            .padding([6, 14]);
        let del = button("×")
            .on_press(Message::RemoveSite(idx))
            .padding([6, 10]);

        container(
            row![
                name_in,
                root_in,
                server_in,
                port_in,
                alias_in,
                text(status_text)
                    .size(12)
                    .style(move |_| text_style(status_color))
                    .width(Length::Fixed(70.0)),
                toggle,
                open,
                save,
                del,
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding(12)
        .width(Length::Fill)
        .into()
    }

    fn components_view(&self) -> Element<'_, Message> {
        let comps = &self.components;
        let mut rows: Vec<Element<'_, Message>> = comps
            .iter()
            .map(|c| {
                let installed = c.installed;
                let row_content = row![
                    text(&c.key).size(13).style(move |_| text_style(TEXT)),
                    Space::with_width(Length::Fill),
                    text(&c.description).size(12).style(move |_| text_style(TEXT_MUTED)),
                    text(if installed { "installed" } else { "not installed" })
                        .size(12)
                        .style(move |_| text_style(if installed { SUCCESS } else { TEXT_MUTED })),
                    if installed {
                        button("OK").padding([4, 10]).on_press(Message::Noop)
                    } else {
                        button("Install")
                            .padding([4, 10])
                            .on_press(Message::InstallComponent(c.key.clone()))
                    },
                ]
                .spacing(10)
                .align_y(Alignment::Center);
                container(row_content)
                    .padding(10)
                    .width(Length::Fill)
                    .into()
            })
            .collect();
        rows.push(
            container(text("Components are installed per-OS on demand — nothing is installed automatically.")
                .size(12)
                .style(move |_| text_style(TEXT_MUTED)))
            .padding(10)
            .width(Length::Fill)
            .into(),
        );

        container(
            column![
                text("Components")
                    .size(20)
                    .style(move |_| text_style(TEXT)),
                Space::with_height(Length::Fixed(16.0)),
                text("Install only what you need for this OS platform (lazy, like Android Studio components).")
                    .size(14)
                    .style(move |_| text_style(TEXT_MUTED)),
                Space::with_height(Length::Fixed(12.0)),
                column(rows).spacing(8),
            ]
            .spacing(0),
        )
        .padding(24)
        .width(Length::Fill)
        .into()
    }

    fn settings_view(&self) -> Element<'_, Message> {
        container(
            column![
                text("Cài đặt")
                    .size(20)
                    .style(move |_| text_style(TEXT)),
                Space::with_height(Length::Fixed(16.0)),
                text(
                    "Cấu hình PHP binary, cổng mặc định và tối ưu hóa hệ thống.",
                )
                .size(14)
                .style(move |_| text_style(TEXT_MUTED)),
                Space::with_height(Length::Fixed(24.0)),
                button("Lưu cài đặt")
                    .on_press(Message::Noop)
                    .padding([10, 20]),
            ]
            .spacing(0),
        )
        .padding(24)
        .width(Length::Fill)
        .into()
    }

    fn is_running(&self, idx: usize) -> bool {
        self.running
            .get(&idx)
            .and_then(|s| s.running.lock().ok())
            .map(|g| *g)
            .unwrap_or(false)
    }

    fn stop_child(&mut self, idx: usize) {
        if let Some(slot) = self.running.get(&idx) {
            if let Ok(mut guard) = slot.child.lock() {
                if let Some(mut child) = guard.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
            if let Ok(mut run) = slot.running.lock() {
                *run = false;
            }
        }
        if idx < self.sites.len() {
            self.set_message(
                format!("Đã dừng {}", self.sites[idx].name),
                MessageKind::Info,
            );
        }
    }

    fn set_message(&mut self, msg: impl Into<String>, kind: MessageKind) {
        self.message = Some(msg.into());
        self.message_kind = kind;
    }
}

fn text_style(color: Color) -> iced::widget::text::Style {
    iced::widget::text::Style { color: Some(color) }
}

fn start_server(site: &SiteConfig) -> Result<std::process::Child, String> {
    let exe = std::env::current_exe().ok();
    let bin = exe.and_then(|p| {
        let mut d = p;
        d.pop();
        d.push(if cfg!(windows) { "larva-php.exe" } else { "larva-php" });
        if d.exists() {
            Some(d)
        } else {
            None
        }
    });

    let mut cmd = Command::new(bin.unwrap_or_else(|| PathBuf::from("larva-php")));
    cmd.arg("--root").arg(&site.root);
    cmd.arg("--server-name").arg(&site.server_name);
    cmd.arg("--addr").arg(format!("0.0.0.0:{}", site.port));
    for alias in site.aliases.split(',') {
        let alias = alias.trim();
        if !alias.is_empty() {
            cmd.arg("--vhost").arg(format!("{}={}", alias, site.root));
        }
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    cmd.spawn().map_err(|e| format!("spawn: {}", e))
}

fn open_path(path: &str) -> Result<(), String> {
    if cfg!(windows) {
        Command::new("explorer").arg(path).spawn().map(|_| ()).map_err(|e| e.to_string())
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg(path).spawn().map(|_| ()).map_err(|e| e.to_string())
    } else {
        Command::new("xdg-open").arg(path).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
}
