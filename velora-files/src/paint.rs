//! Drawing the window. Every frame also records where the clickable parts are.

use crate::layout::{HEADER, Style};
use crate::model::{self, Column, Entry, Location};
use crate::tab::Tab;
use crate::window::{Areas, Field, Files, SHORT_PATH, SideItem, TIMER_TIP, View, Zone};
use std::cell::Cell;
use velora_core::gfx::{self, Canvas, Font, RectF, rect};
use velora_core::i18n::tr;
use velora_core::shortcuts;
use velora_core::theme::{Color, Theme};
use velora_core::ui::{Event, Ui};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;
use windows::core::Result;

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Left,
    Center,
    Right,
}

pub struct Painter<'a> {
    pub c: &'a Canvas<'a>,
    pub view: &'a View,
    pub t: &'a Theme,
    pub s: f32,
    pub files: &'a Files,
    pub zones: Vec<(Zone, RectF)>,
}

fn inset(r: RectF, x: f32, y: f32) -> RectF {
    RectF { left: r.left + x, top: r.top + y, right: r.right - x, bottom: r.bottom - y }
}

fn width(r: &RectF) -> f32 {
    r.right - r.left
}

fn height(r: &RectF) -> f32 {
    r.bottom - r.top
}

impl Painter<'_> {
    fn text(&self, text: &str, font: &Font, r: RectF, color: Color, align: Align) -> Result<f32> {
        if text.is_empty() || width(&r) <= 0.0 {
            return Ok(0.0);
        }
        let layout = self.view.gfx.layout(text, font, width(&r), height(&r))?;
        let used = gfx::measure(&layout).0.min(width(&r));
        let x = match align {
            Align::Left => r.left,
            Align::Center => r.left + (width(&r) - used) / 2.0,
            Align::Right => r.right - used,
        };
        self.c.text(&layout, x.round(), r.top, color);
        Ok(used)
    }

    fn glyph(&self, glyph: char, r: RectF, color: Color) -> Result<()> {
        self.text(&glyph.to_string(), &self.view.glyphs, r, color, Align::Center).map(|_| ())
    }

    /// Registers a clickable area and paints its hover state.
    fn button(&mut self, zone: Zone, r: RectF, enabled: bool) {
        if enabled {
            if self.files.pressed(zone) {
                self.c.fill_round(r, self.t.shape.radius * self.s, self.t.window.item_hover.faded(0.6));
            } else if self.files.hovered(zone) {
                self.c.fill_round(r, self.t.shape.radius * self.s, self.t.window.item_hover);
            }
            self.zones.push((zone, r));
        }
    }

    fn icon_button(&mut self, zone: Zone, glyph: char, r: RectF, enabled: bool) -> Result<()> {
        self.button(zone, r, enabled);
        self.glyph(glyph, r, if enabled { self.t.colors.text } else { self.t.colors.text_disabled })
    }

    pub fn window(&mut self, areas: &Areas, tabs: &mut [Tab], current: usize) -> Result<()> {
        let s = self.s;
        let line = s.floor().max(1.0);
        if let Some(color) = self.t.window.backdrop(self.view.translucent) {
            self.c.fill(areas.window, color);
        }
        self.tabs(areas, tabs, current)?;
        self.files.buttons.draw(self.files.hwnd, self.c, &self.view.gfx, self.t, width(&areas.window), self.view.translucent)?;
        // One surface, joined to the active tab.
        self.c.fill(areas.bar, self.t.window.layer);
        self.c.fill(RectF { top: areas.side.top, ..areas.window }, self.t.window.body);
        self.c.fill(rect(0.0, areas.side.top - line, width(&areas.window), line), self.t.colors.stroke);
        let tab = &mut tabs[current];
        self.bar(tab)?;
        unsafe { self.c.dc.PushAxisAlignedClip(&areas.side, D2D1_ANTIALIAS_MODE_ALIASED) };
        let side = self.side(areas, tab);
        unsafe { self.c.dc.PopAxisAlignedClip() };
        side?;
        self.c.fill(rect(areas.content.left - line, areas.side.top, line, height(&areas.side)), self.t.colors.stroke);
        self.content(areas, tab)?;
        self.status(areas, tab)?;
        let ui = Ui {
            gfx: &self.view.gfx,
            t: self.t,
            fonts: &self.view.fonts,
            s,
            canvas: Some(self.c),
            pointer: self.files.pointer.get(),
            event: Event::None,
            active: &Cell::new(None),
            clip: areas.window,
        };
        self.files.tips.draw(&ui, areas.window);
        Ok(())
    }

    fn tabs(&mut self, areas: &Areas, tabs: &[Tab], current: usize) -> Result<()> {
        let s = self.s;
        let r = areas.tabs;
        // What is left moves the window.
        let room = width(&r) - 72.0 * s;
        let each = (room / tabs.len() as f32).min(220.0 * s).floor();
        let line = s.floor().max(1.0);
        let mut x = r.left;
        for (i, tab) in tabs.iter().enumerate() {
            let shape = RectF { left: x, top: r.top, right: x + each, bottom: r.bottom };
            let active = i == current;
            let over = self.files.hovered(Zone::Tab(i)) || self.files.hovered(Zone::TabClose(i));
            if active {
                self.c.fill(shape, self.t.window.layer);
            } else if over {
                self.c.fill(shape, self.t.window.item_hover);
            }
            if !active && i + 1 != current {
                self.c.fill(rect(shape.right - line, r.top + 10.0 * s, line, height(&r) - 20.0 * s), self.t.colors.stroke);
            }
            self.zones.push((Zone::Tab(i), shape));
            let icon = 16.0 * s;
            let left = shape.left + 12.0 * s;
            let middle = (shape.top + shape.bottom) / 2.0;
            self.location_icon(&tab.location, rect(left, middle - icon / 2.0, icon, icon))?;
            let close = rect(shape.right - 28.0 * s, middle - 10.0 * s, 20.0 * s, 20.0 * s);
            let label = RectF { left: left + icon + 8.0 * s, right: close.left - 4.0 * s, ..shape };
            let color = if active { self.t.colors.text } else { self.t.colors.text_secondary };
            self.text(&tab.title, &self.view.text, label, color, Align::Left)?;
            self.button(Zone::TabClose(i), close, true);
            // On the others it only gets in the way.
            if active || over {
                self.text("\u{E8BB}", &self.view.tiny_glyphs, close, self.t.colors.text_secondary, Align::Center)?;
            }
            x += each;
        }
        let add = rect(x + 6.0 * s, (r.top + r.bottom) / 2.0 - 11.0 * s, 22.0 * s, 22.0 * s);
        self.button(Zone::NewTab, add, true);
        self.text("\u{E710}", &self.view.small_glyphs, add, self.t.colors.text_secondary, Align::Center)?;
        self.tip(Zone::NewTab, tr("New tab", "Pestaña nueva"), "files_new_tab", add);
        Ok(())
    }

    fn location_icon(&self, location: &Location, r: RectF) -> Result<()> {
        match location {
            Location::Home => self.glyph('\u{E80F}', r, self.t.colors.accent),
            Location::Search { .. } => self.glyph('\u{E721}', r, self.t.colors.text_secondary),
            Location::Folder(pidl) => {
                let size = width(&r).round() as u32;
                let key = location.name();
                if let Some(bitmap) = self.files.images.borrow_mut().get(pidl, &key, size, true) {
                    self.c.image(&bitmap, rect(r.left.round(), r.top.round(), size as f32, size as f32), 1.0);
                }
                Ok(())
            }
        }
    }

    /// Everything between the tabs and the contents, in one line.
    fn bar(&mut self, tab: &Tab) -> Result<()> {
        let s = self.s;
        let bar = self.files.bar(tab, self.files.writing());
        let above = self.files.parent_of(&tab.location).is_some();
        let travel = [
            (Zone::Back, '\u{E72B}', !tab.back.is_empty(), tr("Back", "Atrás"), "files_back"),
            (Zone::Forward, '\u{E72A}', !tab.forward.is_empty(), tr("Forward", "Adelante"), "files_forward"),
            (Zone::Up, '\u{E74A}', above, tr("Up one folder", "Subir una carpeta"), "files_up"),
            (Zone::Refresh, '\u{E72C}', true, tr("Refresh", "Actualizar"), "files_refresh"),
        ];
        for ((zone, glyph, enabled, name, keys), r) in travel.into_iter().zip(bar.travel) {
            self.icon_button(zone, glyph, r, enabled)?;
            self.tip(zone, name, keys, r);
        }
        if let Some(r) = bar.path {
            self.path(r, tab)?;
        }
        for &((command, glyph, name), r) in &bar.actions {
            let enabled = self.files.enabled(command, tab);
            let color = if enabled { self.t.colors.text } else { self.t.colors.text_disabled };
            let name = tr(name.0, name.1);
            self.button(Zone::Command(command), r, enabled);
            self.glyph(glyph, RectF { right: r.left + height(&r), ..r }, color)?;
            if width(&r) > height(&r) + s {
                self.text(name, &self.view.text, RectF { left: r.left + height(&r), ..r }, color, Align::Left)?;
            } else {
                self.tip(Zone::Command(command), name, command.keys(), r);
            }
        }
        for x in bar.lines {
            self.c.fill(rect(x, bar.search.top + 8.0 * s, s.floor().max(1.0), height(&bar.search) - 16.0 * s), self.t.colors.stroke);
        }
        self.search(bar.search, bar.search_open, tab)
    }

    fn search(&mut self, r: RectF, open: bool, tab: &Tab) -> Result<()> {
        let s = self.s;
        if !open {
            self.icon_button(Zone::Search, '\u{E721}', r, true)?;
            self.tip(Zone::Search, tr("Search", "Buscar"), "files_search", r);
            return Ok(());
        }
        let editing = self.files.editing() == Some(Field::Search);
        self.field(r, editing, self.files.hovered(Zone::Search));
        if !editing {
            self.c.stroke_round(r, self.t.shape.radius * s, s.floor().max(1.0), self.t.colors.stroke);
        }
        let glass = rect(r.right - 30.0 * s, r.top, 28.0 * s, height(&r));
        self.zones.push((Zone::Search, r));
        if matches!(tab.location, Location::Search { .. }) {
            let clear = inset(glass, 3.0 * s, 5.0 * s);
            self.button(Zone::SearchClear, clear, true);
            self.text("\u{E711}", &self.view.small_glyphs, clear, self.t.colors.text_secondary, Align::Center)?;
        } else {
            self.text("\u{E721}", &self.view.small_glyphs, glass, self.t.colors.text_secondary, Align::Center)?;
        }
        if !editing {
            let (text, color) = match &tab.location {
                Location::Search { query, .. } => (query.as_str(), self.t.colors.text),
                _ => (tr("Search", "Buscar"), self.t.colors.text_secondary),
            };
            self.text(text, &self.view.text, RectF { left: r.left + 12.0 * s, right: glass.left, ..r }, color, Align::Left)?;
        }
        Ok(())
    }

    /// The path in short: the folder and the one it is in. A click turns it into a box with all of it.
    fn path(&mut self, r: RectF, tab: &Tab) -> Result<()> {
        let s = self.s;
        let editing = self.files.editing() == Some(Field::Address);
        let over = matches!(self.files.hover.get(), Some(Zone::Address | Zone::Crumb(_)));
        self.field(r, editing, over);
        self.zones.push((Zone::Address, r));
        if editing {
            return Ok(());
        }
        let icon = 16.0 * s;
        let at = rect(r.left + 10.0 * s, (r.top + r.bottom - icon) / 2.0, icon, icon);
        self.location_icon(&tab.location, at)?;
        let crumbs = self.files.crumbs(&tab.location);
        let mut first = crumbs.len().saturating_sub(SHORT_PATH);
        let end = r.right - 10.0 * s;
        let mut x = at.right + 8.0 * s;
        // While searching in a narrow window there is only room for the icon, or for one name.
        let room = end - x;
        if room < 40.0 * s {
            return Ok(());
        }
        let narrow = room < 100.0 * s;
        if narrow {
            first = crumbs.len().saturating_sub(1);
        }
        if first > 0 && !narrow {
            let more = rect(x - 3.0 * s, r.top + 5.0 * s, 22.0 * s, height(&r) - 10.0 * s);
            self.button(Zone::Above, more, true);
            self.text("\u{E712}", &self.view.small_glyphs, more, self.t.colors.text_secondary, Align::Center)?;
            self.tip(Zone::Above, tr("Folders above", "Carpetas de arriba"), "", more);
            x = more.right;
        }
        let measure = |name: &str| -> Result<f32> {
            Ok(gfx::measure(&self.view.gfx.layout(name, &self.view.text, 2000.0 * s, height(&r))?).0.ceil())
        };
        let arrow = 18.0 * s;
        let widths = crumbs.iter().map(|(name, _)| measure(name)).collect::<Result<Vec<f32>>>()?;
        // The name of the folder matters most, so the one before it gives way.
        while first + 1 < crumbs.len() && x + widths[first..].iter().map(|w| w + arrow).sum::<f32>() > end {
            first += 1;
        }
        for i in first..crumbs.len() {
            if i > 0 && !narrow {
                let gap = rect(x, r.top, arrow, height(&r));
                self.text("\u{E76C}", &self.view.tiny_glyphs, gap, self.t.colors.text_secondary, Align::Center)?;
                x += arrow;
            }
            let last = i + 1 == crumbs.len();
            let name = RectF { left: x, right: (x + widths[i] + s).min(end), ..r };
            self.zones.push((Zone::Crumb(i), name));
            self.text(&crumbs[i].0, &self.view.text, name, if last { self.t.colors.text } else { self.t.colors.text_secondary }, Align::Left)?;
            x = name.right;
        }
        Ok(())
    }

    /// A place to write in.
    fn field(&self, r: RectF, editing: bool, over: bool) {
        let radius = self.t.shape.radius * self.s;
        self.c.fill_round(r, radius, self.t.window.control);
        if editing {
            self.c.stroke_round(r, radius, self.s.floor().max(1.0), self.t.colors.accent);
        } else if over {
            self.c.fill_round(r, radius, self.t.window.item_hover);
        }
    }

    /// What a symbol is for, with its keys, when the mouse rests on it.
    fn tip(&self, zone: Zone, name: &str, keys: &str, r: RectF) {
        if self.files.hovered(zone) {
            let keys = if keys.is_empty() { String::new() } else { shortcuts::hint(keys) };
            let label = if keys.is_empty() { name.to_owned() } else { format!("{name} ({keys})") };
            self.files.tips.note(self.files.hwnd, TIMER_TIP, &label, r);
        }
    }

    fn side(&mut self, areas: &Areas, tab: &Tab) -> Result<()> {
        let s = self.s;
        let r = areas.side;
        let row = self.t.window.sidebar_row * s;
        let mut y = r.top + 6.0 * s - self.files.side_scroll.get();
        let here = tab.location.name();
        let items = self.files.side.borrow();
        let (first, gap) = (items.iter().position(SideItem::is_pinned).unwrap_or(2), self.files.gap.get());
        let mut line = None;
        for (i, item) in items.iter().enumerate() {
            if gap.is_some_and(|gap| first + gap == i) {
                line = Some(y);
            }
            let SideItem::Place { name, location, .. } = item else {
                self.c.fill(rect(r.left + 12.0 * s, y + 5.0 * s, width(&r) - 24.0 * s, s.floor()), self.t.colors.stroke);
                y += 11.0 * s;
                continue;
            };
            let button = rect(r.left + 6.0 * s, y, width(&r) - 12.0 * s, row - 2.0 * s);
            if button.bottom > r.top && button.top < r.bottom {
                let active = !matches!(tab.location, Location::Search { .. }) && item.name_id() == here;
                if active || self.files.dropping(Zone::Side(i)) {
                    self.c.fill_round(button, self.t.shape.radius * s, self.t.window.item_hover);
                    let bar = rect(button.left, button.top + 7.0 * s, 3.0 * s, height(&button) - 14.0 * s);
                    self.c.fill_round(bar, 1.5 * s, self.t.colors.accent);
                }
                self.button(Zone::Side(i), button, true);
                let icon = (self.t.window.sidebar_icon * s).round();
                let top = y + (row - 2.0 * s - icon) / 2.0;
                self.location_icon(location, rect(button.left + 12.0 * s, top, icon, icon))?;
                let label = RectF { left: button.left + 22.0 * s + icon, right: button.right - 6.0 * s, ..button };
                self.text(name, &self.view.text, label, self.t.colors.text, Align::Left)?;
            }
            y += row;
        }
        if let Some(y) = line {
            // Where the folders that are being dragged would go.
            let thick = (2.0 * s).round();
            self.c.fill_round(rect(r.left + 10.0 * s, (y - s - thick / 2.0).round(), width(&r) - 20.0 * s, thick), thick / 2.0, self.t.colors.accent);
        }
        let edge = rect(r.right - 3.0 * s, r.top, 6.0 * s, height(&r));
        self.zones.push((Zone::SideEdge, edge));
        Ok(())
    }

    fn content(&mut self, areas: &Areas, tab: &Tab) -> Result<()> {
        let r = areas.content;
        if tab.entries.is_empty() {
            let message = match (&tab.error, tab.loading) {
                (Some(error), _) => error.clone(),
                (None, true) => String::new(), // Usually over before anyone could read it.
                (None, false) if matches!(tab.location, Location::Search { .. }) => {
                    tr("No items match your search.", "Ningún elemento coincide con la búsqueda.").into()
                }
                (None, false) => tr("This folder is empty.", "Esta carpeta está vacía.").into(),
            };
            let at = rect(r.left, r.top + 40.0 * self.s, width(&r), 30.0 * self.s);
            self.text(&message, &self.view.text, at, self.t.colors.text_secondary, Align::Center)?;
            return Ok(());
        }
        unsafe { self.c.dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED) };
        let drawn = self.entries(areas, tab);
        unsafe { self.c.dc.PopAxisAlignedClip() };
        drawn
    }

    fn entries(&mut self, areas: &Areas, tab: &Tab) -> Result<()> {
        let s = self.s;
        let r = areas.content;
        let scroll = tab.scroll.round();
        let (dx, dy) = (r.left, r.top - scroll);
        let shift = |q: RectF| RectF { left: q.left + dx, top: q.top + dy, right: q.right + dx, bottom: q.bottom + dy };
        for block in &tab.geometry.blocks {
            if let Some(title) = &block.section.title {
                let at = rect(r.left + 18.0 * s, block.title_y + dy, width(&r), 40.0 * s);
                self.text(title, &self.view.strong, at, self.t.colors.text, Align::Left)?;
            }
        }
        for range in tab.geometry.visible(scroll, scroll + height(&r)) {
            let style = tab.geometry.blocks.iter().find(|b| b.first <= range.start && range.start < b.first + b.section.count);
            let Some(style) = style.map(|b| b.section.style) else { continue };
            for i in range {
                let Some(at) = tab.geometry.rect(i).map(shift) else { continue };
                self.entry(tab, i, &tab.entries[i], at, style)?;
            }
        }
        // Headers stay in view while their list scrolls under them.
        for block in tab.geometry.blocks.iter().filter(|b| b.section.style == Style::Details) {
            let end = block.end();
            let y = (block.header_y + dy).max(r.top).min((end + dy - HEADER * s).max(block.header_y + dy));
            if y < r.bottom && y > r.top - HEADER * s {
                self.header(tab, rect(r.left, y, width(&r), HEADER * s), block.section.title.is_none())?;
            }
        }
        if let Some(area) = self.files.marquee() {
            let area = shift(area);
            self.c.fill(area, self.t.colors.accent.alpha(0.25));
            self.c.stroke_round(area, 0.5, 1.0, self.t.colors.accent.alpha(0.9));
        }
        self.scrollbar(areas, tab);
        Ok(())
    }

    fn scrollbar(&mut self, areas: &Areas, tab: &Tab) {
        let s = self.s;
        let r = areas.content;
        let Some((top, length)) = scroll_thumb(tab, height(&r), s) else { return };
        let track = rect(r.right - 14.0 * s, r.top, 14.0 * s, height(&r));
        let wide = self.files.hovered(Zone::Scrollbar) || self.files.pressed(Zone::Scrollbar);
        let thickness = if wide { 6.0 * s } else { 3.0 * s };
        let thumb = rect(r.right - 4.0 * s - thickness, r.top + top, thickness, length);
        self.c.fill_round(thumb, thickness / 2.0, self.t.colors.text_disabled);
        self.zones.push((Zone::Scrollbar, track));
    }

    fn header(&mut self, tab: &Tab, r: RectF, sortable: bool) -> Result<()> {
        let s = self.s;
        self.c.fill(r, self.t.window.body);
        self.c.fill(rect(r.left, r.bottom - s.floor(), width(&r), s.floor()), self.t.colors.stroke);
        let sort = self.files.sort.get();
        for (column, at) in self.files.columns(tab, &r, s) {
            let label = match column {
                Column::Name => tr("Name", "Nombre"),
                Column::Place => tr("Location", "Ubicación"),
                Column::Modified => tr("Date modified", "Fecha de modificación"),
                Column::Kind => tr("Type", "Tipo"),
                Column::Size => tr("Size", "Tamaño"),
            };
            if sortable {
                self.button(Zone::Header(column), inset(at, 2.0 * s, 3.0 * s), true);
            }
            let align = if column == Column::Size { Align::Right } else { Align::Left };
            let used = self.text(label, &self.view.small, inset(at, 8.0 * s, 0.0), self.t.colors.text_secondary, align)?;
            if sortable && sort.column == column {
                let glyph = if sort.descending { "\u{E70D}" } else { "\u{E70E}" };
                let x = if align == Align::Right { at.right - used - 26.0 * s } else { at.left + used + 12.0 * s };
                let arrow = rect(x, at.top, 14.0 * s, height(&at));
                self.text(glyph, &self.view.small_glyphs, arrow, self.t.colors.text_secondary, Align::Center)?;
            }
            if column != Column::Name {
                self.zones.push((Zone::HeaderEdge(column), rect(at.left - 4.0 * s, at.top, 8.0 * s, height(&at))));
            }
        }
        Ok(())
    }

    fn entry(&mut self, tab: &Tab, index: usize, e: &Entry, at: RectF, style: Style) -> Result<()> {
        let s = self.s;
        let gap = if style == Style::Details { 1.0 * s } else { 2.0 * s };
        let frame = inset(at, gap, gap);
        let hovered = self.files.hovered(Zone::Item(index)) || self.files.dropping(Zone::Item(index));
        if e.selected {
            self.c.fill_round(frame, self.t.shape.radius * s, if hovered { self.t.colors.selection_hover } else { self.t.colors.selection });
        } else if hovered {
            self.c.fill_round(frame, self.t.shape.radius * s, self.t.window.item_hover);
        }
        if tab.focus == Some(index) && self.files.shows_focus() {
            self.c.stroke_round(frame, self.t.shape.radius * s, s.floor().max(1.0), self.t.colors.text_disabled);
        }
        let faded = e.hidden || self.files.cut.borrow().contains(&e.id);
        let opacity = if faded { 0.5 } else { 1.0 };
        let color = |c: Color| if faded { c.alpha(c.a * 0.6) } else { c };
        let renaming = self.files.renaming() == Some(index);
        match style {
            Style::Details => {
                let row = RectF { left: at.left - 12.0 * s, right: at.right + 12.0 * s, ..at };
                for (column, cell) in self.files.columns(tab, &row, s) {
                    let mut inner = inset(cell, 8.0 * s, 0.0);
                    let secondary = color(self.t.colors.text_secondary);
                    match column {
                        Column::Name => {
                            let icon = (self.t.files.row_icon * s).round();
                            let top = (at.top + at.bottom - icon) / 2.0;
                            self.entry_icon(e, rect(inner.left + 2.0 * s, top, icon, icon), true, opacity);
                            inner.left += 12.0 * s + icon;
                            if !renaming {
                                self.text(&e.name, &self.view.text, inner, color(self.t.colors.text), Align::Left)?;
                            }
                        }
                        Column::Place => {
                            self.text(&e.place, &self.view.small, inner, secondary, Align::Left)?;
                        }
                        Column::Modified => {
                            let date = model::format_date(e.modified);
                            self.text(&date, &self.view.small, inner, secondary, Align::Left)?;
                        }
                        Column::Kind => {
                            self.text(&e.kind, &self.view.small, inner, secondary, Align::Left)?;
                        }
                        Column::Size => {
                            if let Some(size) = e.size.filter(|_| !e.folder) {
                                let size = model::format_size_kb(size);
                                self.text(&size, &self.view.small, inner, secondary, Align::Right)?;
                            }
                        }
                    }
                }
            }
            Style::Icons(size) => {
                let icon = (size * s).round();
                let left = (at.left + at.right - icon) / 2.0;
                self.entry_icon(e, rect(left, at.top + 6.0 * s, icon, icon), size < 40.0, opacity);
                if !renaming {
                    let label = RectF { left: at.left + 6.0 * s, right: at.right - 6.0 * s, top: at.top + 10.0 * s + icon, bottom: at.bottom - 2.0 * s };
                    let layout = self.view.gfx.layout(&e.name, &self.view.label, width(&label), height(&label))?;
                    self.c.text(&layout, label.left, label.top, color(self.t.colors.text));
                }
            }
            Style::Tiles => {
                let icon = (self.t.files.tile_icon * s).round();
                self.entry_icon(e, rect(at.left + 10.0 * s, (at.top + at.bottom - icon) / 2.0, icon, icon), true, opacity);
                let left = at.left + 20.0 * s + icon;
                // The text block is 66 high; taller tiles centre it.
                let above = at.top + ((at.bottom - at.top) - 66.0 * s) / 2.0;
                let line = |top: f32, h: f32| RectF { left, right: at.right - 10.0 * s, top: above + top * s, bottom: above + (top + h) * s };
                let Some((free, total)) = e.space else {
                    if !renaming {
                        self.text(&e.name, &self.view.text, line(13.0, 20.0), color(self.t.colors.text), Align::Left)?;
                    }
                    let second = if e.place.is_empty() { e.kind.to_string() } else { e.place.clone() };
                    self.text(&second, &self.view.small, line(33.0, 18.0), color(self.t.colors.text_secondary), Align::Left)?;
                    return Ok(());
                };
                if !renaming {
                    self.text(&e.name, &self.view.text, line(6.0, 20.0), color(self.t.colors.text), Align::Left)?;
                }
                let bar = line(29.0, 6.0);
                let used = 1.0 - free as f32 / total as f32;
                self.c.fill_round(bar, 3.0 * s, self.t.colors.stroke);
                                let filled = RectF { right: bar.left + width(&bar) * used, ..bar };
                self.c.fill_round(filled, 3.0 * s, if used > 0.9 { self.t.colors.danger } else { self.t.colors.accent });
                let summary = format!(
                    "{} {} {}",
                    model::format_size(free),
                    tr("free of", "libres de"),
                    model::format_size(total)
                );
                self.text(&summary, &self.view.small, line(38.0, 18.0), color(self.t.colors.text_secondary), Align::Left)?;
            }
        }
        Ok(())
    }

    fn entry_icon(&self, e: &Entry, r: RectF, icon_only: bool, opacity: f32) {
        let size = width(&r).round();
        let key = if icon_only { &e.icon_key } else { &e.id };
        let image = self.files.images.borrow_mut().get(&e.pidl, key, size as u32, icon_only);
        let Some(bitmap) = image else { return };
        let (w, h) = gfx::bitmap_size(&bitmap);
        // Thumbnails keep their proportions, centred in the square.
        let k = (size / w.max(h)).min(1.0);
        let (w, h) = ((w * k).round(), (h * k).round());
        let at = rect((r.left + (size - w) / 2.0).round(), (r.top + (size - h) / 2.0).round(), w, h);
        self.c.image(&bitmap, at, opacity);
        if let Some(arrow) = self.view.arrow.as_ref().filter(|_| e.link) {
            let side = (size * 0.5).clamp(12.0 * self.s, 32.0 * self.s).round();
            // The arrow sits in the lower-left corner of its own image.
            self.c.image(arrow, rect(r.left.round(), (r.bottom - side).round(), side, side), opacity);
        }
    }

    fn status(&mut self, areas: &Areas, tab: &Tab) -> Result<()> {
        let s = self.s;
        let r = areas.status;
        let count = tab.entries.len();
        let word = |n: usize| if n == 1 { tr("item", "elemento") } else { tr("items", "elementos") };
        let mut text = format!("{count} {}", word(count));
        let (selected, size) = tab
            .selection()
            .fold((0usize, 0u64), |(n, size), e| (n + 1, size + e.size.filter(|_| !e.folder).unwrap_or(0)));
        if selected > 0 {
            let word = if selected == 1 { tr("selected", "seleccionado") } else { tr("selected", "seleccionados") };
            text += &format!("     {selected} {word}");
            if size > 0 {
                text += &format!("  {}", model::format_size(size));
            }
        }
        if tab.loading {
            text += &format!("     {}", tr("Working on it…", "En proceso…"));
        }
        let at = RectF { left: r.left + 14.0 * s, right: r.right - 90.0 * s, ..r };
        self.text(&text, &self.view.small, at, self.t.colors.text_secondary, Align::Left)?;
        let style = self.files.style.get();
        for (i, (zone, glyph, on)) in [
            (Zone::Style(Style::Details), '\u{E8FD}', style == Style::Details),
            (Zone::Style(Style::Icons(96.0)), '\u{ECA5}', matches!(style, Style::Icons(_))),
        ]
        .into_iter()
        .enumerate()
        {
            let at = rect(r.right - (74.0 - 34.0 * i as f32) * s, r.top + 1.0 * s, 30.0 * s, height(&r) - 2.0 * s);
            if on {
                self.c.fill_round(at, self.t.shape.radius * s, self.t.window.item_hover);
            }
            self.icon_button(zone, glyph, at, true)?;
        }
        Ok(())
    }
}

/// Top and length of the scroll thumb, relative to the content area.
pub fn scroll_thumb(tab: &Tab, visible: f32, s: f32) -> Option<(f32, f32)> {
    let total = tab.geometry.height;
    if total <= visible {
        return None;
    }
    let length = (visible * visible / total).max(32.0 * s);
    Some((tab.scroll / (total - visible) * (visible - length), length))
}
