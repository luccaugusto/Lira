//! A scrolling list or grid over many same-sized items that builds only the visible ones and
//! loads its items a page at a time.
//!
//! A screen owns a [`Pages`] per list. Its `update` forwards the list's scroll messages to
//! [`Pages::scrolled`] and the list's new length to [`Pages::reset`]; both answer with the
//! [`LoadPage`]s to query, and the screen hands each result to [`Pages::loaded`]. Its `view`
//! renders the list with [`virtual_list`].

use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Range, RangeInclusive};
use std::rc::Rc;

use iced::widget::{Id, Space, column, container, responsive, row, scrollable};
use iced::{Element, Fill, Size};

/// Items per page.
pub const PAGE_SIZE: usize = 200;
/// Pages loaded beyond the visible ones, on each side.
const LOOKAHEAD_PAGES: usize = 1;
/// Pages kept beyond the visible ones, on each side; farther pages are dropped.
const KEPT_PAGES: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Layout {
    /// One item per row.
    List { row_height: f32 },
    /// As many columns as fit cells at least `min_cell_width` wide.
    Grid {
        min_cell_width: f32,
        cell_height: f32,
        spacing: f32,
    },
}

impl Layout {
    pub fn columns(&self, width: f32) -> usize {
        match *self {
            Layout::List { .. } => 1,
            Layout::Grid {
                min_cell_width,
                spacing,
                ..
            } => {
                let fit = ((width + spacing) / (min_cell_width + spacing)).floor();
                if fit.is_finite() && fit >= 1.0 {
                    fit as usize
                } else {
                    1
                }
            }
        }
    }

    /// Height of one row of items, including the space below it.
    fn line_height(&self) -> f32 {
        match *self {
            Layout::List { row_height } => row_height,
            Layout::Grid {
                cell_height,
                spacing,
                ..
            } => cell_height + spacing,
        }
    }

    pub fn content_height(&self, total: usize, width: f32) -> f32 {
        total.div_ceil(self.columns(width)) as f32 * self.line_height()
    }

    /// The items at least partly inside a `width` × `height` viewport scrolled `offset` down.
    /// The offset is clamped as the scrollable clamps it, which it does without reporting when
    /// the content shrinks or the viewport grows.
    pub fn visible(&self, total: usize, width: f32, offset: f32, height: f32) -> Range<usize> {
        let columns = self.columns(width);
        let line = self.line_height();
        let lines = total.div_ceil(columns);
        let height = height.max(0.0);
        let offset = offset.clamp(0.0, (self.content_height(total, width) - height).max(0.0));
        let first = ((offset / line).floor() as usize).min(lines);
        let end = (((offset + height) / line).ceil() as usize).clamp(first, lines);
        (first * columns).min(total)..(end * columns).min(total)
    }
}

/// Where a list is scrolled to and its size on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub offset: f32,
    pub width: f32,
    pub height: f32,
}

/// A list only reports its viewport once it can scroll, so until then this assumes a large
/// window: a list that fits on screen is then loaded whole.
impl Default for Viewport {
    fn default() -> Self {
        Self {
            offset: 0.0,
            width: 2560.0,
            height: 1440.0,
        }
    }
}

impl From<scrollable::Viewport> for Viewport {
    fn from(viewport: scrollable::Viewport) -> Self {
        let bounds = viewport.bounds();
        Self {
            offset: viewport.absolute_offset().y,
            width: bounds.width,
            height: bounds.height,
        }
    }
}

/// A request to load page `page` (items `offset()..offset() + limit()`); hand the result to
/// [`Pages::loaded`] with this same value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadPage {
    pub page: usize,
    generation: u64,
}

impl LoadPage {
    pub fn offset(&self) -> i64 {
        (self.page * PAGE_SIZE) as i64
    }

    pub fn limit(&self) -> i64 {
        PAGE_SIZE as i64
    }
}

/// The loaded pages of one list, around where it is scrolled to.
#[derive(Debug)]
pub struct Pages<T> {
    layout: Layout,
    total: usize,
    viewport: Viewport,
    generation: u64,
    pages: BTreeMap<usize, Vec<T>>,
    /// Pages still shown but loaded before the last [`Pages::reset`].
    stale: BTreeSet<usize>,
    requested: BTreeSet<usize>,
}

impl<T> Pages<T> {
    /// An empty list; call [`Pages::reset`] with its length to start loading.
    pub fn new(layout: Layout) -> Self {
        Self {
            layout,
            total: 0,
            viewport: Viewport::default(),
            generation: 0,
            pages: BTreeMap::new(),
            stale: BTreeSet::new(),
            requested: BTreeSet::new(),
        }
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        self.pages.get(&(index / PAGE_SIZE))?.get(index % PAGE_SIZE)
    }

    /// The items in view.
    pub fn visible(&self) -> Range<usize> {
        self.layout.visible(
            self.total,
            self.viewport.width,
            self.viewport.offset,
            self.viewport.height,
        )
    }

    /// The loaded items in view.
    pub fn visible_items(&self) -> impl Iterator<Item = &T> {
        self.visible().filter_map(|index| self.get(index))
    }

    /// The list now has `total` items and what was loaded may be out of date. Loaded pages
    /// stay on screen until their reloads arrive; loads already under way are ignored.
    pub fn reset(&mut self, total: usize) -> Vec<LoadPage> {
        self.total = total;
        self.generation += 1;
        self.requested.clear();
        let count = page_count(total);
        self.pages.retain(|&page, _| page < count);
        self.stale = self.pages.keys().copied().collect();
        self.load_needed()
    }

    /// The list scrolled or changed size; drops pages far from the viewport.
    pub fn scrolled(&mut self, viewport: Viewport) -> Vec<LoadPage> {
        self.viewport = viewport;
        let kept = kept_pages(self.visible());
        self.pages.retain(|page, _| kept.contains(page));
        self.stale.retain(|page| kept.contains(page));
        self.load_needed()
    }

    pub fn loaded(&mut self, load: LoadPage, items: Vec<T>) {
        if load.generation != self.generation || !self.requested.remove(&load.page) {
            return;
        }
        if kept_pages(self.visible()).contains(&load.page) {
            self.stale.remove(&load.page);
            self.pages.insert(load.page, items);
        }
    }

    /// The load failed; the page is asked for again on the next scroll.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "library screens report failed queries")
    )]
    pub fn failed(&mut self, load: LoadPage) {
        if load.generation == self.generation {
            self.requested.remove(&load.page);
        }
    }

    fn load_needed(&mut self) -> Vec<LoadPage> {
        wanted_pages(self.visible(), self.total)
            .filter(|page| !self.pages.contains_key(page) || self.stale.contains(page))
            .filter(|&page| self.requested.insert(page))
            .map(|page| LoadPage {
                page,
                generation: self.generation,
            })
            .collect()
    }
}

fn page_count(total: usize) -> usize {
    total.div_ceil(PAGE_SIZE)
}

/// First and last page holding `visible`; an empty range counts as the item at its start.
fn visible_pages(visible: &Range<usize>) -> (usize, usize) {
    let first = visible.start / PAGE_SIZE;
    let last = visible.end.saturating_sub(1).max(visible.start) / PAGE_SIZE;
    (first, last)
}

fn wanted_pages(visible: Range<usize>, total: usize) -> Range<usize> {
    let (first, last) = visible_pages(&visible);
    first.saturating_sub(LOOKAHEAD_PAGES)..(last + 1 + LOOKAHEAD_PAGES).min(page_count(total))
}

fn kept_pages(visible: Range<usize>) -> RangeInclusive<usize> {
    let (first, last) = visible_pages(&visible);
    first.saturating_sub(KEPT_PAGES)..=last + KEPT_PAGES
}

/// Renders `pages` as a scrollable list: `view_item` builds each visible item, sized to the
/// layout's row or cell; items not loaded yet are blank. `on_scroll` reports every scroll and
/// resize, for [`Pages::scrolled`].
pub fn virtual_list<'a, T, M: 'a>(
    pages: &'a Pages<T>,
    view_item: impl Fn(usize, &'a T) -> Element<'a, M> + 'a,
    on_scroll: impl Fn(Viewport) -> M + 'a,
) -> VirtualList<'a, T, M> {
    VirtualList {
        pages,
        view_item: Rc::new(view_item),
        on_scroll: Rc::new(on_scroll),
        id: None,
    }
}

pub struct VirtualList<'a, T, M> {
    pages: &'a Pages<T>,
    view_item: Rc<dyn Fn(usize, &'a T) -> Element<'a, M> + 'a>,
    on_scroll: Rc<dyn Fn(Viewport) -> M + 'a>,
    id: Option<Id>,
}

impl<T, M> VirtualList<'_, T, M> {
    /// Names the scrollable, for scroll operations.
    pub fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }
}

impl<'a, T, M: 'a> From<VirtualList<'a, T, M>> for Element<'a, M> {
    fn from(list: VirtualList<'a, T, M>) -> Self {
        responsive(move |size| content(&list, size)).into()
    }
}

fn content<'a, T, M: 'a>(list: &VirtualList<'a, T, M>, size: Size) -> Element<'a, M> {
    let pages = list.pages;
    let layout = pages.layout;
    let total = pages.total;
    let columns = layout.columns(size.width);
    let line = layout.line_height();
    let visible = layout.visible(total, size.width, pages.viewport.offset, size.height);
    let first_line = visible.start / columns;
    let end_line = visible.end.div_ceil(columns);

    let item = |index: usize, height: f32| -> Element<'a, M> {
        let inner: Element<'a, M> = match pages.get(index) {
            Some(item) => (list.view_item)(index, item),
            None => Space::new().into(),
        };
        container(inner)
            .width(Fill)
            .height(height)
            .clip(true)
            .into()
    };

    let mut lines = Vec::with_capacity(end_line - first_line + 2);
    lines.push(Space::new().height(first_line as f32 * line).into());
    for line_index in first_line..end_line {
        let start = line_index * columns;
        let line_element: Element<'a, M> = match layout {
            Layout::List { row_height } => item(start, row_height),
            Layout::Grid {
                cell_height,
                spacing,
                ..
            } => {
                let cells = (start..start + columns).map(|index| {
                    if index < total {
                        item(index, cell_height)
                    } else {
                        Space::new().width(Fill).into()
                    }
                });
                container(row(cells).spacing(spacing))
                    .width(Fill)
                    .height(line)
                    .into()
            }
        };
        lines.push(line_element);
    }
    let after = total.div_ceil(columns).saturating_sub(end_line);
    lines.push(Space::new().height(after as f32 * line).into());

    let on_scroll = list.on_scroll.clone();
    let mut scrollable = scrollable(column(lines).width(Fill))
        .width(Fill)
        .height(Fill)
        .on_scroll(move |viewport| on_scroll(viewport.into()));
    if let Some(id) = &list.id {
        scrollable = scrollable.id(id.clone());
    }
    scrollable.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: Layout = Layout::List { row_height: 50.0 };
    const GRID: Layout = Layout::Grid {
        min_cell_width: 150.0,
        cell_height: 200.0,
        spacing: 10.0,
    };

    fn viewport(offset: f32, height: f32) -> Viewport {
        Viewport {
            offset,
            width: 800.0,
            height,
        }
    }

    fn pages_of(loads: &[LoadPage]) -> Vec<usize> {
        loads.iter().map(|load| load.page).collect()
    }

    #[test]
    fn list_shows_the_rows_the_viewport_touches() {
        assert_eq!(LIST.visible(30_000, 800.0, 0.0, 500.0), 0..10);
        assert_eq!(LIST.visible(30_000, 800.0, 25.0, 500.0), 0..11);
        assert_eq!(LIST.visible(30_000, 800.0, 10_000.0, 500.0), 200..210);
        assert_eq!(LIST.visible(5, 800.0, 0.0, 500.0), 0..5);
        assert_eq!(LIST.visible(0, 800.0, 0.0, 500.0), 0..0);
        assert_eq!(LIST.visible(100, 800.0, 999_999.0, 500.0), 90..100);
    }

    #[test]
    fn an_offset_past_the_end_is_clamped_like_the_scrollable_does() {
        // Scrolled to 500 in a 500 px window, then the window grew so all 20 rows fit.
        assert_eq!(LIST.visible(20, 800.0, 500.0, 1400.0), 0..20);
        assert_eq!(LIST.visible(20, 800.0, 500.0, 700.0), 6..20);
        // 12 items in 5 columns are 3 lines, 630 px.
        assert_eq!(GRID.visible(12, 800.0, 2000.0, 1000.0), 0..12);
        assert_eq!(GRID.visible(30, 800.0, 2000.0, 500.0), 15..30);
    }

    #[test]
    fn grid_fits_as_many_columns_as_the_width_allows() {
        assert_eq!(GRID.columns(149.0), 1);
        assert_eq!(GRID.columns(150.0), 1);
        assert_eq!(GRID.columns(310.0), 2);
        assert_eq!(GRID.columns(800.0), 5);
        assert_eq!(GRID.columns(0.0), 1);
        assert_eq!(LIST.columns(2000.0), 1);
    }

    #[test]
    fn grid_shows_whole_lines_of_cells() {
        // 5 columns, lines 210 px apart.
        assert_eq!(GRID.visible(1000, 800.0, 0.0, 400.0), 0..10);
        assert_eq!(GRID.visible(1000, 800.0, 420.0, 400.0), 10..20);
        assert_eq!(GRID.visible(12, 800.0, 0.0, 1000.0), 0..12);
        assert_eq!(GRID.content_height(12, 800.0), 630.0);
    }

    #[test]
    fn reset_loads_the_visible_page_and_one_more() {
        let mut pages = Pages::<u32>::new(LIST);
        pages.scrolled(viewport(0.0, 500.0));
        assert_eq!(pages_of(&pages.reset(30_000)), vec![0, 1]);
    }

    #[test]
    fn reset_before_any_scroll_loads_a_short_list_whole() {
        let mut pages = Pages::<u32>::new(LIST);
        assert_eq!(pages_of(&pages.reset(12)), vec![0]);
        let mut pages = Pages::<u32>::new(LIST);
        assert!(pages.reset(0).is_empty());
    }

    #[test]
    fn scrolling_loads_missing_pages_once() {
        let mut pages = Pages::<u32>::new(LIST);
        pages.scrolled(viewport(0.0, 500.0));
        let first = pages.reset(30_000);
        for load in first {
            pages.loaded(load, vec![0; PAGE_SIZE]);
        }

        // Rows 400..410 are on page 2; page 1 is already loaded.
        assert_eq!(
            pages_of(&pages.scrolled(viewport(20_000.0, 500.0))),
            vec![2, 3]
        );
        assert!(pages.scrolled(viewport(20_010.0, 500.0)).is_empty());
        // Rows 590..610 straddle pages 2 and 3.
        assert_eq!(
            pages_of(&pages.scrolled(viewport(29_500.0, 1000.0))),
            vec![4]
        );
    }

    #[test]
    fn last_page_has_no_lookahead_past_the_end() {
        let mut pages = Pages::<u32>::new(LIST);
        pages.reset(1000);
        let loads = pages.scrolled(viewport(49_500.0, 500.0));
        assert_eq!(pages_of(&loads), vec![3, 4]);
    }

    #[test]
    fn pages_more_than_five_away_are_dropped() {
        let mut pages = Pages::<u32>::new(LIST);
        pages.scrolled(viewport(0.0, 500.0));
        for load in pages.reset(30_000) {
            pages.loaded(load, vec![7; PAGE_SIZE]);
        }
        assert_eq!(pages.get(10), Some(&7));

        // Page 6 is in view: page 1 is five away and stays, page 0 goes.
        pages.scrolled(viewport(6.0 * 200.0 * 50.0, 500.0));
        assert_eq!(pages.get(10), None);
        assert_eq!(pages.get(210), Some(&7));

        pages.scrolled(viewport(7.0 * 200.0 * 50.0, 500.0));
        assert_eq!(pages.get(210), None);
    }

    #[test]
    fn a_page_that_arrives_after_scrolling_far_away_is_not_kept() {
        let mut pages = Pages::<u32>::new(LIST);
        pages.scrolled(viewport(0.0, 500.0));
        let loads = pages.reset(30_000);
        pages.scrolled(viewport(100.0 * 200.0 * 50.0, 500.0));
        pages.loaded(loads[0], vec![1; PAGE_SIZE]);
        assert_eq!(pages.get(0), None);

        // It is asked for again on the way back.
        assert!(pages_of(&pages.scrolled(viewport(0.0, 500.0))).contains(&0));
    }

    #[test]
    fn reset_reloads_shown_pages_and_ignores_older_loads() {
        let mut pages = Pages::<u32>::new(LIST);
        pages.scrolled(viewport(0.0, 500.0));
        let old = pages.reset(30_000);
        pages.loaded(old[0], vec![1; PAGE_SIZE]);

        let new = pages.reset(30_000);
        assert_eq!(pages_of(&new), vec![0, 1]);
        // The old page 1 arriving now is ignored, and the old page 0 stays until replaced.
        pages.loaded(old[1], vec![1; PAGE_SIZE]);
        assert_eq!(pages.get(PAGE_SIZE), None);
        assert_eq!(pages.get(0), Some(&1));

        pages.loaded(new[0], vec![2; PAGE_SIZE]);
        assert_eq!(pages.get(0), Some(&2));
        assert!(pages.scrolled(viewport(0.0, 500.0)).is_empty());
    }

    #[test]
    fn reset_to_a_shorter_list_drops_pages_past_its_end() {
        let mut pages = Pages::<u32>::new(LIST);
        pages.scrolled(viewport(0.0, 500.0));
        for load in pages.reset(30_000) {
            pages.loaded(load, vec![1; PAGE_SIZE]);
        }
        pages.reset(150);
        assert_eq!(pages.get(PAGE_SIZE), None);
        assert_eq!(pages.get(0), Some(&1));
    }

    #[test]
    fn reset_to_a_short_list_while_scrolled_far_shows_it_from_the_top() {
        let mut pages = Pages::<u32>::new(LIST);
        pages.reset(30_000);
        pages.scrolled(viewport(100.0 * 200.0 * 50.0, 700.0));
        assert_eq!(pages_of(&pages.reset(12)), vec![0]);
        assert_eq!(pages.visible(), 0..12);
        // Taller than the viewport, it shows its end.
        pages.reset(20);
        assert_eq!(pages.visible(), 6..20);
    }

    #[test]
    fn a_failed_page_is_asked_for_again_on_the_next_scroll() {
        let mut pages = Pages::<u32>::new(LIST);
        pages.scrolled(viewport(0.0, 500.0));
        let loads = pages.reset(30_000);
        pages.failed(loads[0]);
        assert_eq!(pages_of(&pages.scrolled(viewport(0.0, 500.0))), vec![0]);
    }

    #[test]
    fn grid_pages_count_items_not_lines() {
        let mut pages = Pages::<u32>::new(GRID);
        pages.reset(30_000);
        // 5 columns: lines 40..45 hold items 200..225, all on page 1.
        let loads = pages.scrolled(Viewport {
            offset: 40.0 * 210.0,
            width: 800.0,
            height: 1000.0,
        });
        assert_eq!(pages.visible(), 200..225);
        assert_eq!(pages_of(&loads), vec![2]);
    }

    #[test]
    fn load_page_covers_its_items() {
        let mut pages = Pages::<u32>::new(LIST);
        pages.scrolled(viewport(20_000.0, 500.0));
        let loads = pages.reset(30_000);
        assert_eq!(
            loads
                .iter()
                .map(|l| (l.offset(), l.limit()))
                .collect::<Vec<_>>(),
            vec![(200, 200), (400, 200), (600, 200)]
        );
    }
}
