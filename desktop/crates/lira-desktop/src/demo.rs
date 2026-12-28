//! A throwaway 30 000-item screen for measuring the virtual list and cover loading, started
//! with `lira --demo-list` (`--grid` starts in grid mode, `--bench` starts the benchmark). The
//! benchmark scrolls the list top to bottom twice and reports frame intervals and memory on
//! screen and on stderr.

use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::widget::operation::{AbsoluteOffset, scroll_by, scroll_to};
use iced::widget::{button, column, container, row, text};
use iced::{Element, Fill, Subscription, Task, Theme};
use lira_core::model::Track;

use crate::covers::{CoverCache, CoverKey, CoverSource};
use crate::widget::cover::{self, Covers};
use crate::widget::track_row::{self, DownloadState, track_row};
use crate::widget::virtual_list::{Layout, LoadPage, Pages, Viewport, virtual_list};

const TOTAL: usize = 30_000;
const SCROLL_PER_FRAME: f32 = 1000.0;
const PASSES: usize = 2;
const GRID_COVER: f32 = 150.0;
const LIST_ID: &str = "demo-list";

pub fn run() -> iced::Result {
    iced::application(Demo::new, Demo::update, Demo::view)
        .title("Lira list demo")
        .theme(Demo::theme)
        .subscription(Demo::subscription)
        .run()
}

#[derive(Debug, Clone)]
enum Message {
    Scrolled(Viewport),
    PageLoaded(LoadPage, Vec<Track>),
    Cover(cover::Loaded),
    ToggleGrid,
    StartBenchmark,
    Frame(Instant),
    Tick,
    Pressed,
}

struct Demo {
    grid: bool,
    pages: Pages<Track>,
    covers: Covers,
    cache: CoverCache,
    benchmark: Option<Benchmark>,
    report: String,
    rss_kb: u64,
}

struct Benchmark {
    passes: usize,
    last_frame: Option<Instant>,
    intervals: Vec<Duration>,
    rss_kb: Vec<u64>,
}

impl Demo {
    fn new() -> (Self, Task<Message>) {
        let dir = std::env::temp_dir().join("lira-demo-covers");
        let _ = std::fs::remove_dir_all(&dir);
        let mut demo = Self {
            grid: false,
            pages: Pages::new(list_layout(false)),
            covers: Covers::default(),
            cache: CoverCache::new(dir, Arc::new(FakeCovers), None),
            benchmark: None,
            report: String::new(),
            rss_kb: rss_kb(),
        };
        let loads = demo.pages.reset(TOTAL);
        let mut start = load_pages(loads);
        if std::env::args().any(|arg| arg == "--grid") {
            start = start.chain(Task::done(Message::ToggleGrid));
        }
        if std::env::args().any(|arg| arg == "--bench") {
            start = start.chain(Task::done(Message::StartBenchmark));
        }
        (demo, start)
    }

    fn theme(&self) -> Theme {
        crate::theme::theme(true)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Scrolled(viewport) => {
                let loads = self.pages.scrolled(viewport);
                Task::batch([load_pages(loads), self.show_covers()])
            }
            Message::PageLoaded(load, tracks) => {
                self.pages.loaded(load, tracks);
                self.show_covers()
            }
            Message::Cover(loaded) => {
                self.covers.loaded(loaded);
                Task::none()
            }
            Message::ToggleGrid => {
                self.grid = !self.grid;
                self.pages = Pages::new(list_layout(self.grid));
                self.covers = Covers::default();
                let loads = self.pages.reset(TOTAL);
                Task::batch([
                    load_pages(loads),
                    scroll_to(LIST_ID, AbsoluteOffset { x: 0.0, y: 0.0 }),
                ])
            }
            Message::StartBenchmark => {
                self.benchmark = Some(Benchmark {
                    passes: 0,
                    last_frame: None,
                    intervals: Vec::new(),
                    rss_kb: vec![rss_kb()],
                });
                self.report = "Benchmark running…".into();
                scroll_to(LIST_ID, AbsoluteOffset { x: 0.0, y: 0.0 })
            }
            Message::Frame(at) => self.frame(at),
            Message::Tick => {
                self.rss_kb = rss_kb();
                Task::none()
            }
            Message::Pressed => Task::none(),
        }
    }

    fn frame(&mut self, at: Instant) -> Task<Message> {
        let Some(benchmark) = &mut self.benchmark else {
            return Task::none();
        };
        if let Some(last) = benchmark.last_frame.replace(at) {
            benchmark.intervals.push(at - last);
        }
        let viewport = self.pages.viewport();
        let end = self.pages.layout().content_height(TOTAL, viewport.width) - viewport.height;
        if viewport.offset < end - 1.0 {
            return scroll_by(
                LIST_ID,
                AbsoluteOffset {
                    x: 0.0,
                    y: SCROLL_PER_FRAME,
                },
            );
        }
        benchmark.passes += 1;
        benchmark.rss_kb.push(rss_kb());
        benchmark.last_frame = None;
        if benchmark.passes < PASSES {
            return scroll_to(LIST_ID, AbsoluteOffset { x: 0.0, y: 0.0 });
        }
        let benchmark = self.benchmark.take().expect("benchmark is running");
        self.report = benchmark.report();
        eprintln!("{}", self.report);
        Task::none()
    }

    fn show_covers(&mut self) -> Task<Message> {
        let grid = self.grid;
        let keys: Vec<CoverKey> = self
            .pages
            .visible_items()
            .filter_map(|track| cover_key(track, grid))
            .collect();
        self.covers.show(keys, &self.cache).map(Message::Cover)
    }

    fn view(&self) -> Element<'_, Message> {
        let toolbar = row![
            button(text(if self.grid {
                "Show as list"
            } else {
                "Show as grid"
            }))
            .on_press(Message::ToggleGrid),
            button(text("Benchmark: scroll top to bottom twice"))
                .on_press_maybe(self.benchmark.is_none().then_some(Message::StartBenchmark)),
            text(format!("RSS {} MB", self.rss_kb / 1024)),
            text(&self.report),
        ]
        .spacing(12)
        .padding(8)
        .align_y(iced::Alignment::Center);

        let grid = self.grid;
        let list = virtual_list(
            &self.pages,
            move |index, track| {
                if grid {
                    self.grid_cell(track)
                } else {
                    track_row(track, index % 13 != 0, download_state(index))
                        .cover(track_row::cover_key(track).and_then(|key| self.covers.get(&key)))
                        .on_press(Message::Pressed)
                        .into()
                }
            },
            Message::Scrolled,
        )
        .id(LIST_ID);

        column![toolbar, container(list).width(Fill).height(Fill)].into()
    }

    fn grid_cell<'a>(&'a self, track: &'a Track) -> Element<'a, Message> {
        let handle = cover_key(track, true).and_then(|key| self.covers.get(&key));
        column![
            cover::cover(handle, GRID_COVER, 1.0),
            text(&track.name).size(14).wrapping(text::Wrapping::None),
            text(&track.artist_names)
                .size(12)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(4)
        .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let tick = iced::time::every(Duration::from_secs(1)).map(|_| Message::Tick);
        if self.benchmark.is_some() {
            Subscription::batch([tick, iced::window::frames().map(Message::Frame)])
        } else {
            tick
        }
    }
}

impl Benchmark {
    fn report(&self) -> String {
        let mut sorted = self.intervals.clone();
        sorted.sort();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let count = sorted.len().max(1);
        let p99 = sorted.get(count * 99 / 100).copied().unwrap_or_default();
        let worst = sorted.last().copied().unwrap_or_default();
        let slow = sorted
            .iter()
            .filter(|d| **d > Duration::from_millis(20))
            .count();
        let rss: Vec<String> = self
            .rss_kb
            .iter()
            .map(|kb| format!("{} MB", kb / 1024))
            .collect();
        format!(
            "{} frames, p99 {:.1} ms, worst {:.1} ms, {} over 20 ms; RSS start/pass 1/pass 2: {}",
            sorted.len(),
            ms(p99),
            ms(worst),
            slow,
            rss.join(" / ")
        )
    }
}

fn list_layout(grid: bool) -> Layout {
    if grid {
        Layout::Grid {
            min_cell_width: GRID_COVER,
            cell_height: GRID_COVER + 48.0,
            spacing: 16.0,
        }
    } else {
        Layout::List {
            row_height: track_row::HEIGHT,
        }
    }
}

fn cover_key(track: &Track, grid: bool) -> Option<CoverKey> {
    if grid {
        Some(CoverKey::new(
            track.image_item_id.clone()?,
            track.image_tag.clone()?,
            2 * GRID_COVER as u32,
        ))
    } else {
        track_row::cover_key(track)
    }
}

fn download_state(index: usize) -> Option<DownloadState> {
    match index % 17 {
        1 => Some(DownloadState::Done),
        2 => Some(DownloadState::Queued),
        3 => Some(DownloadState::Downloading),
        4 => Some(DownloadState::Failed),
        _ => None,
    }
}

/// Pages come from a fake query that takes a few milliseconds, like the database.
fn load_pages(loads: Vec<LoadPage>) -> Task<Message> {
    Task::batch(loads.into_iter().map(|load| {
        Task::perform(
            async move {
                tokio::time::sleep(Duration::from_millis(5)).await;
                let start = load.offset() as usize;
                (start..(start + load.limit() as usize).min(TOTAL))
                    .map(fake_track)
                    .collect()
            },
            move |tracks| Message::PageLoaded(load, tracks),
        )
    }))
}

fn fake_track(index: usize) -> Track {
    Track {
        id: format!("track{index}"),
        name: format!("Song number {index} with a reasonably long title"),
        album_id: Some(format!("album{}", index / 12)),
        album_name: Some(format!("Album {}", index / 12)),
        artist_names: format!("Artist {}, Guest {}", index % 97, index % 31),
        disc_number: Some(1),
        track_number: Some((index % 12 + 1) as i32),
        duration_ms: Some(120_000 + (index as i64 * 7919) % 300_000),
        // Songs of one album share its cover.
        image_item_id: Some(format!("album{}", index / 12)),
        image_tag: Some("t".into()),
        is_favorite: index.is_multiple_of(7),
        date_created: None,
    }
}

/// Makes a 16 × 16 single-colour BMP per item after a network-like delay.
struct FakeCovers;

#[async_trait::async_trait]
impl CoverSource for FakeCovers {
    async fn fetch(&self, key: &CoverKey) -> anyhow::Result<Vec<u8>> {
        tokio::time::sleep(Duration::from_millis(30)).await;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.item_id.hash(&mut hasher);
        let [b, g, r, ..] = hasher.finish().to_le_bytes();
        Ok(bmp(16, [b, g, r]))
    }
}

fn bmp(side: u32, bgr: [u8; 3]) -> Vec<u8> {
    let pixels = side * side * 3;
    let mut out = Vec::with_capacity(54 + pixels as usize);
    out.extend_from_slice(b"BM");
    for value in [54 + pixels, 0, 54, 40, side, side] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    for value in [0, pixels, 2835, 2835, 0, 0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for _ in 0..side * side {
        out.extend_from_slice(&bgr);
    }
    out
}

/// The process's resident memory in kB, from `/proc`.
fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("VmRSS:"))?
                .trim()
                .trim_end_matches("kB")
                .trim()
                .parse()
                .ok()
        })
        .unwrap_or(0)
}
