use super::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

const PLAIN: Held = Held { ctrl: false, shift: false };
const CTRL: Held = Held { ctrl: true, shift: false };
const SHIFT: Held = Held { ctrl: false, shift: true };

/// Something that looks like a screen with two windows.
fn picture(w: u32, h: u32) -> Pixels {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let window = (0.10..0.55).contains(&fx) && (0.15..0.70).contains(&fy);
            let other = (0.45..0.85).contains(&fx) && (0.35..0.90).contains(&fy);
            let line = |step: u32| y % step < 3 && x % 97 < 70;
            let color = if window {
                if line(17) { [70, 70, 70] } else { [250, 250, 250] }
            } else if other {
                if line(21) { [200, 170, 90] } else { [40, 34, 30] }
            } else {
                [(150.0 + 90.0 * fx) as u8, (90.0 + 80.0 * fy) as u8, (30.0 + 40.0 * fx) as u8]
            };
            data.extend([color[0], color[1], color[2], 255]);
        }
    }
    Pixels { width: w, height: h, data }
}

fn editor_with(kind: Kind, at_once: bool, config: Config, dark: bool, size: (u32, u32), scale: f32) -> Editor {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let theme = Theme::prepare(if dark { "dark" } else { "light" }, false);
    let view = Rc::new(View { gfx: Rc::new(Gfx::new().unwrap()), theme, config });
    let (w, h) = (size.0 as f32, size.1 as f32);
    let windows = vec![rect(w * 0.10, h * 0.15, w * 0.45, h * 0.55), rect(w * 0.45, h * 0.35, w * 0.40, h * 0.55)];
    let screen = Screen { picture: picture(size.0, size.1), monitors: vec![(rect(0.0, 0.0, w, h), scale)], windows, pointer: (5.0, 5.0) };
    Editor::new(view, screen, kind, at_once, Memory::default()).unwrap()
}

fn editor() -> Editor {
    editor_with(Kind::Picture, false, Config::default(), true, (1600, 900), 1.0)
}

impl Editor {
    fn drag(&self, from: Point, to: Point, held: Held) -> Option<Outcome> {
        self.moved(from, held);
        let first = self.pressed(from, held, false);
        self.moved(((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0), held);
        self.moved(to, held);
        self.released(to).or(first)
    }

    fn click(&self, p: Point) -> Option<Outcome> {
        self.moved(p, PLAIN);
        self.panels(None, Event::None);
        self.pressed(p, PLAIN, false).or(self.released(p))
    }

    fn press(&self, key: char) -> Option<Outcome> {
        self.key(VIRTUAL_KEY(key as u16), PLAIN)
    }

    fn chosen(&self) -> [f32; 4] {
        let a = self.area.get().expect("an area");
        [a.left, a.top, a.right, a.bottom]
    }

    /// Where a button is, looked for by its name.
    fn button(&self, name: &str) -> Point {
        self.panels(None, Event::None);
        let panels = self.panels.borrow().clone();
        for panel in panels {
            let mut x = panel.left + 8.0;
            while x < panel.right {
                for y in [panel.top + 20.0, panel.bottom - 20.0] {
                    self.pointer.set((x, y));
                    self.panels(None, Event::None);
                    if self.tip.borrow().as_ref().is_some_and(|(t, _)| t.starts_with(name)) {
                        return (x, y);
                    }
                }
                x += 4.0;
            }
        }
        panic!("no button called {name}");
    }
}

#[test]
fn dragging_chooses_an_area_and_a_click_a_window() {
    let e = editor();
    assert_eq!(e.drag((300.0, 200.0), (700.0, 500.0), PLAIN), None);
    assert_eq!(e.chosen(), [300.0, 200.0, 701.0, 501.0]);
    let e = editor();
    e.click((1200.0, 600.0));
    assert_eq!(e.chosen(), [720.0, 315.0, 1360.0, 810.0]);
    // On the wallpaper there is nothing to choose.
    let e = editor();
    e.click((1500.0, 100.0));
    assert!(e.area.get().is_none());
}

#[test]
fn an_area_never_leaves_the_screen() {
    let e = editor();
    e.drag((1500.0, 800.0), (1900.0, 1200.0), PLAIN);
    assert_eq!(e.chosen(), [1500.0, 800.0, 1600.0, 900.0]);
    // Carried past the edge it keeps its size.
    e.drag((1550.0, 850.0), (1900.0, 850.0), PLAIN);
    assert_eq!(e.chosen(), [1500.0, 800.0, 1600.0, 900.0]);
    e.drag((1550.0, 850.0), (50.0, 850.0), PLAIN);
    assert_eq!(e.chosen(), [0.0, 800.0, 100.0, 900.0]);
}

#[test]
fn handles_change_the_size_and_can_turn_it_over() {
    let e = editor();
    e.drag((300.0, 200.0), (699.0, 499.0), PLAIN);
    e.drag((700.0, 500.0), (650.0, 450.0), PLAIN);
    assert_eq!(e.chosen(), [300.0, 200.0, 650.0, 450.0]);
    // Shift moves the other side too.
    e.drag((650.0, 325.0), (640.0, 325.0), SHIFT);
    assert_eq!(e.chosen(), [310.0, 200.0, 640.0, 450.0]);
    // Past the opposite corner.
    e.drag((310.0, 200.0), (700.0, 500.0), PLAIN);
    assert_eq!(e.chosen(), [640.0, 450.0, 700.0, 500.0]);
}

#[test]
fn arrows_move_the_area_and_change_it_with_shift() {
    let e = editor();
    e.drag((300.0, 200.0), (699.0, 499.0), PLAIN);
    e.key(VK_RIGHT, PLAIN);
    e.key(VK_UP, PLAIN);
    assert_eq!(e.chosen(), [301.0, 199.0, 701.0, 499.0]);
    e.key(VK_LEFT, SHIFT);
    assert_eq!(e.chosen(), [301.0, 199.0, 700.0, 499.0]);
    e.key(VK_UP, Held { ctrl: true, shift: true });
    assert_eq!(e.chosen(), [301.0, 198.0, 700.0, 500.0]);
}

#[test]
fn marks_are_drawn_undone_and_done_again() {
    let e = editor();
    e.drag((300.0, 200.0), (900.0, 700.0), PLAIN);
    e.press('A');
    e.drag((400.0, 300.0), (600.0, 400.0), PLAIN);
    e.press('R');
    e.drag((420.0, 320.0), (500.0, 380.0), CTRL);
    {
        let marks = e.marks.borrow();
        assert_eq!((marks[0].tool, marks[0].to), (Tool::Arrow, (600.0, 400.0)));
        assert_eq!(marks[1].to, (500.0, 400.0), "with Ctrl it is a square");
    }
    // A slip leaves nothing, and nothing to undo.
    e.drag((700.0, 600.0), (701.0, 600.0), PLAIN);
    assert_eq!(e.marks.borrow().len(), 2);
    e.key(VK_Z, CTRL);
    assert_eq!(e.marks.borrow().len(), 1);
    e.key(VK_Z, CTRL);
    e.key(VK_Z, CTRL);
    assert!(e.marks.borrow().is_empty());
    e.key(VK_Z, Held { ctrl: true, shift: true });
    e.key(VK_Y, CTRL);
    assert_eq!(e.marks.borrow().len(), 2);
}

#[test]
fn a_mark_can_be_chosen_moved_changed_and_deleted() {
    let e = editor();
    e.drag((300.0, 200.0), (900.0, 700.0), PLAIN);
    e.press('D');
    e.drag((400.0, 300.0), (600.0, 300.0), PLAIN);
    // The same key leaves the tool.
    e.press('D');
    e.drag((500.0, 301.0), (520.0, 341.0), PLAIN);
    assert_eq!(e.marks.borrow()[0].from, (420.0, 340.0));
    // By one of its ends.
    e.drag((420.0, 340.0), (420.0, 400.0), PLAIN);
    assert_eq!((e.marks.borrow()[0].from, e.marks.borrow()[0].to), ((420.0, 400.0), (620.0, 340.0)));
    let before = e.marks.borrow()[0].size;
    e.wheel(3.0);
    assert_eq!(e.marks.borrow()[0].size, before + 3.0);
    e.set_color(PALETTE[5]);
    assert_eq!(e.marks.borrow()[0].color, PALETTE[5]);
    assert_eq!(e.chosen()[0], 300.0, "the area stays");
    e.key(VK_DELETE, PLAIN);
    assert!(e.marks.borrow().is_empty());
    for _ in 0..5 {
        e.key(VK_Z, CTRL);
    }
    assert_eq!((e.marks.borrow()[0].from, e.marks.borrow()[0].size), ((400.0, 300.0), before));
}

#[test]
fn text_is_written_where_it_is_clicked() {
    let e = editor();
    e.drag((300.0, 200.0), (900.0, 700.0), PLAIN);
    e.press('T');
    e.click((400.0, 300.0));
    assert!(e.is_typing());
    e.typed("a");
    e.typed("ñ");
    // While writing, letters are letters and not tools.
    assert_eq!(e.press('P'), None);
    e.key(VK_RETURN, PLAIN);
    e.typed("dos");
    e.key(VK_UP, PLAIN);
    e.key(VK_HOME, PLAIN);
    e.typed("X");
    e.key(VK_END, PLAIN);
    e.key(VK_BACK, PLAIN);
    assert_eq!(e.marks.borrow()[0].text, "Xa\ndos");
    let one = e.marks.borrow()[0].extent;
    assert!(one.0 > 20.0 && one.1 > 2.0 * e.marks.borrow()[0].letters(), "{one:?}");
    // Escape only ends the text.
    assert_eq!(e.key(VK_ESCAPE, PLAIN), None);
    assert!(!e.is_typing() && e.marks.borrow().len() == 1);
    // One left empty never was.
    e.click((600.0, 500.0));
    e.key(VK_RETURN, CTRL);
    assert_eq!(e.marks.borrow().len(), 1);
    e.key(VK_Z, CTRL);
    assert!(e.marks.borrow().is_empty());
}

#[test]
fn numbers_follow_each_other() {
    let e = editor();
    e.drag((300.0, 200.0), (900.0, 700.0), PLAIN);
    e.press('N');
    e.click((400.0, 300.0));
    e.drag((500.0, 300.0), (600.0, 400.0), PLAIN);
    e.click((700.0, 300.0));
    let numbers: Vec<u32> = e.marks.borrow().iter().map(|m| m.number).collect();
    assert_eq!(numbers, [1, 2, 3]);
    assert!(e.marks.borrow()[1].points() && !e.marks.borrow()[2].points());
}

#[test]
fn keys_do_what_those_of_flameshot_do() {
    let e = editor();
    assert_eq!(e.key(VK_RETURN, PLAIN), Some(Outcome::Accept));
    e.key(VK_A, CTRL);
    assert_eq!(e.chosen(), [0.0, 0.0, 1600.0, 900.0]);
    assert_eq!(e.key(VK_C, CTRL), Some(Outcome::Copy));
    assert_eq!(e.key(VK_S, CTRL), Some(Outcome::Save));
    assert_eq!(e.key(VK_S, Held { ctrl: true, shift: true }), Some(Outcome::SaveAs));
    assert_eq!(e.key(VK_P, CTRL), Some(Outcome::Pin));
    assert_eq!(e.key(VK_Q, CTRL), Some(Outcome::Close));
    e.key(VK_BACK, CTRL);
    assert!(e.area.get().is_none());
    assert_eq!(e.key(VK_ESCAPE, PLAIN), Some(Outcome::Close));
}

#[test]
fn a_colour_can_be_taken_from_the_screen_or_from_around_the_pointer() {
    let e = editor();
    e.drag((300.0, 200.0), (900.0, 700.0), PLAIN);
    e.press('G');
    e.moved((400.0, 173.0), PLAIN);
    e.pressed((400.0, 173.0), PLAIN, false);
    e.released((400.0, 173.0));
    let taken = e.memory.borrow().color;
    assert_eq!(taken.hex(), e.color_at((400.0, 173.0)).unwrap().hex());
    assert_eq!(e.chosen()[0], 300.0);
    // The first is above the pointer.
    e.right_pressed((600.0, 400.0));
    e.moved((600.0, 342.0), PLAIN);
    assert_eq!(e.right_released((600.0, 342.0)), None);
    assert_eq!(e.memory.borrow().color, PALETTE[0]);
    assert!(e.ring.get().is_none());
    // Letting it go in the middle keeps them there, for a click.
    e.right_pressed((600.0, 400.0));
    e.right_released((600.0, 400.0));
    assert!(e.ring.get().is_some());
    e.key(VK_ESCAPE, PLAIN);
    assert!(e.ring.get().is_none());
}

#[test]
fn the_buttons_work_and_do_not_draw() {
    let e = editor();
    e.drag((300.0, 200.0), (900.0, 700.0), PLAIN);
    let pencil = e.button(Tool::Pencil.name());
    e.click(pencil);
    assert_eq!(e.tool.get(), Tool::Pencil);
    assert!(e.marks.borrow().is_empty());
    let copy = e.button(&format!("{} · Ctrl+C", tr("Copy", "Copiar")));
    assert_eq!(e.click(copy), Some(Outcome::Copy));
    // Pressing one button and letting go on another does nothing.
    let save = e.button(&format!("{} · Ctrl+S", tr("Save", "Guardar")));
    e.moved(copy, PLAIN);
    e.pressed(copy, PLAIN, false);
    assert_eq!(e.released(save), None);
}

#[test]
fn it_can_be_kept_as_soon_as_it_is_chosen() {
    let e = editor_with(Kind::Picture, true, Config::default(), true, (1600, 900), 1.0);
    assert_eq!(e.drag((300.0, 200.0), (700.0, 500.0), PLAIN), Some(Outcome::Accept));
    let picture = e.picture().unwrap();
    assert_eq!((picture.width, picture.height), (401, 301));
}

#[test]
fn a_video_is_chosen_the_same_way() {
    let e = editor_with(Kind::Video, false, Config::default(), true, (1600, 900), 1.0);
    e.click((1200.0, 600.0));
    assert_eq!(e.key(VK_RETURN, PLAIN), Some(Outcome::Record));
    // Its keys are not those of the tools.
    e.press('P');
    assert_eq!(e.tool.get(), Tool::Move);
    let record = e.button(tr("Record · Enter", "Grabar · Enter"));
    assert_eq!(e.click(record), Some(Outcome::Record));
    let back = e.button(tr("Take a picture instead", "Mejor una imagen"));
    e.click(back);
    assert_eq!((e.kind.get(), e.chosen()[0]), (Kind::Picture, 720.0));
}

#[test]
fn bars_go_where_there_is_room() {
    let monitor = rect(0.0, 0.0, 1600.0, 900.0);
    let size = (700.0, 90.0);
    let ((x, y), up) = beside(&rect(300.0, 200.0, 400.0, 300.0), &monitor, size, 10.0);
    assert_eq!((x, y, up), (150.0, 510.0, false));
    let ((_, y), up) = beside(&rect(300.0, 400.0, 400.0, 480.0), &monitor, size, 10.0);
    assert_eq!((y, up), (300.0, true));
    let ((x, y), up) = beside(&monitor, &monitor, size, 10.0);
    assert_eq!((x, y, up), (450.0, 800.0, true));
    // At a corner it stays inside.
    let ((x, _), _) = beside(&rect(0.0, 100.0, 50.0, 50.0), &monitor, size, 10.0);
    assert_eq!(x, 10.0);
}

#[test]
fn what_was_chosen_is_there_the_next_time() {
    let mut memory = Memory { color: PALETTE[3], options: false, area: Some([1.0, 2.0, 30.0, 40.0]), ..Memory::default() };
    memory.sizes.insert('P', 9.0);
    memory.manner.plate = true;
    assert_eq!(Memory::read(&memory.write()), memory);
    assert_eq!(Memory::read(&json!({"color": "nope", "area": [1]})), Memory::default());
}

/// Leaves pictures of the bars to look at, in the folder `VELORA_SHEETS` says.
#[test]
fn everything_can_be_painted() {
    let folder = std::env::var("VELORA_SHEETS").ok();
    let show = |name: &str, e: &Editor| {
        let gfx = e.view().gfx.clone();
        let done = gfx.offscreen(e.base.width, e.base.height, |c| e.draw(c)).unwrap();
        if let Some(folder) = &folder {
            std::fs::write(format!("{folder}/{name}.png"), gfx::png(&gfx.wic, &gfx.read(&done).unwrap()).unwrap()).unwrap();
        }
    };
    for (name, dark, size, scale) in [("dark", true, (1920, 1080), 1.5), ("light", false, (1600, 900), 1.0)] {
        let e = editor_with(Kind::Picture, false, Config::default(), dark, size, scale);
        let at = |x: f32, y: f32| (x * size.0 as f32, y * size.1 as f32);
        e.moved(at(0.3, 0.3), PLAIN);
        show(&format!("{name}-1-choosing"), &e);
        e.pressed(at(0.2, 0.2), PLAIN, false);
        e.moved(at(0.6, 0.6), PLAIN);
        show(&format!("{name}-2-dragging"), &e);
        e.released(at(0.8, 0.72));
        for (tool, from, to) in [
            ('P', at(0.22, 0.3), at(0.3, 0.4)), ('A', at(0.35, 0.3), at(0.45, 0.42)), ('S', at(0.48, 0.24), at(0.6, 0.36)), ('R', at(0.62, 0.24), at(0.68, 0.32)),
            ('C', at(0.7, 0.24), at(0.78, 0.36)), ('M', at(0.22, 0.45), at(0.4, 0.45)), ('B', at(0.22, 0.5), at(0.34, 0.6)), ('I', at(0.36, 0.5), at(0.46, 0.6)), ('D', at(0.5, 0.5), at(0.6, 0.45)),
            ('N', at(0.65, 0.5), at(0.7, 0.6)), ('N', at(0.72, 0.5), at(0.72, 0.5)),
        ] {
            e.press(tool);
            e.drag(from, to, PLAIN);
        }
        e.press('T');
        e.set_manner(|m| m.plate = true);
        e.click(at(0.5, 0.62));
        e.typed("Hola, ¿qué tal?\nSegunda línea");
        show(&format!("{name}-3-marks"), &e);
        e.finish_typing();
        let another = e.button(tr("Another colour", "Otro color"));
        e.click(another);
        show(&format!("{name}-4-spectrum"), &e);
        e.key(VK_ESCAPE, PLAIN);
        e.choose_tool(Tool::Text);
        e.click(at(0.4, 0.36));
        e.right_pressed(at(0.5, 0.45));
        e.moved((at(0.5, 0.45).0 + 58.0 * scale, at(0.5, 0.45).1), PLAIN);
        show(&format!("{name}-5-ring"), &e);
        let v = editor_with(Kind::Video, false, Config::default(), dark, size, scale);
        v.moved(at(0.5, 0.02), PLAIN);
        show(&format!("{name}-6-video"), &v);
        v.key(VK_A, CTRL);
        let quality = v.button(tr("Quality of the MP4", "Calidad del MP4"));
        v.moved(quality, PLAIN);
        show(&format!("{name}-7-record"), &v);
    }
}
