//! With documents made by hand, opened by the real engine.

use super::*;
use crate::marks::{PENS, RED, SHAPES};
use std::sync::{Mutex, MutexGuard};
use velora_core::gfx::rect;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

/// The engine only works for one at a time, and tests run together.
static ALONE: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    ALONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn gfx() -> Gfx {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    Gfx::new().unwrap()
}

fn file(objects: &[&str]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut places = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        places.push(out.len());
        let body: Vec<u8> = o.chars().map(|c| c as u8).collect();
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend(body);
        out.extend(b"\nendobj\n");
    }
    let start = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    places.iter().for_each(|p| out.extend(format!("{p:010} 00000 n \n").bytes()));
    out.extend(format!("trailer\n<</Size {}/Root 1 0 R/Info 17 0 R>>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1).bytes());
    out
}

fn stream(text: &str) -> String {
    format!("<</Length {}>>\nstream\n{text}\nendstream", text.chars().count())
}

/// Three pages: one with links, a form and something highlighted; one that is turned and does not start at zero; and one
/// with something to hide.
pub fn sample() -> Vec<u8> {
    let first = stream("BT /F1 18 Tf 40 340 Td (Hola cami\u{F3}n del norte) Tj /F1 11 Tf 0 -40 Td (Visita https://velora.example/ayuda hoy) Tj ET");
    let second = stream("BT /F1 18 Tf 60 340 Td (SEGUNDA girada) Tj ET");
    let third = stream("BT /F1 18 Tf 40 340 Td (SECRETO 4321 final) Tj 0 -60 Td (Lo que queda) Tj ET");
    file(&[
        "<</Type/Catalog/Pages 2 0 R/Outlines 14 0 R/AcroForm<</Fields[10 0 R 11 0 R]/DR<</Font<</F1 7 0 R>>>>/DA(/F1 12 Tf 0 g)/NeedAppearances true>>>>",
        "<</Type/Pages/Kids[3 0 R 4 0 R 5 0 R]/Count 3>>",
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 400]/Resources<</Font<</F1 7 0 R>>>>/Contents 6 0 R/Annots[8 0 R 9 0 R 10 0 R 11 0 R 12 0 R]>>",
        "<</Type/Page/Parent 2 0 R/MediaBox[10 20 310 420]/Rotate 90/Resources<</Font<</F1 7 0 R>>>>/Contents 13 0 R>>",
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 400]/Resources<</Font<</F1 7 0 R>>>>/Contents 16 0 R>>",
        &first,
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>",
        "<</Type/Annot/Subtype/Link/Rect[40 330 120 360]/Border[0 0 0]/Dest[5 0 R/XYZ 0 350 0]>>",
        "<</Type/Annot/Subtype/Link/Rect[200 330 280 360]/Border[0 0 0]/A<</S/URI/URI(file:///C:/Windows/notepad.exe)>>>>",
        "<</Type/Annot/Subtype/Widget/FT/Tx/T(nombre)/Rect[40 200 200 224]/DA(/F1 12 Tf 0 g)/F 4/P 3 0 R>>",
        "<</Type/Annot/Subtype/Widget/FT/Btn/T(acepto)/Rect[40 160 60 180]/F 4/P 3 0 R/MK<</CA(4)>>/AP<</N<</Yes 18 0 R/Off 19 0 R>>>>/AS/Off/V/Off>>",
        "<</Type/Annot/Subtype/Highlight/Rect[40 95 140 115]/QuadPoints[40 115 140 115 40 95 140 95]/C[1 0.9 0.3]/Contents(De otro programa)/F 4>>",
        &second,
        "<</Type/Outlines/First 15 0 R/Last 15 0 R/Count 1>>",
        "<</Title(Cap\u{ED}tulo secreto)/Parent 14 0 R/Dest[5 0 R/XYZ 0 350 0]>>",
        &third,
        "<</Title(Documento de prueba)/Author(Nadie)/CreationDate(D:20261228103015-06'00')>>",
        "<</Type/XObject/Subtype/Form/BBox[0 0 20 20]/Length 24>>\nstream\n0 0 0 rg 4 4 12 12 re f\nendstream",
        "<</Type/XObject/Subtype/Form/BBox[0 0 20 20]/Length 0>>\nstream\n\nendstream",
    ])
}

fn open(data: Vec<u8>) -> Pdf {
    Pdf::open(Arc::new(data), None).unwrap()
}

fn said(c: &Content) -> String {
    c.letters.iter().map(|l| l.letter).collect()
}

fn drawn(pdf: &Pdf, index: usize, scale: f32) -> Pixels {
    let (w, h) = pdf.sizes()[index];
    let whole = ((w * scale) as i32, (h * scale) as i32);
    pdf.draw(index, 0, whole, (0, 0), (whole.0 as u32, whole.1 as u32), false, &|| false).unwrap()
}

fn colour(p: &Pixels, x: f32, y: f32) -> [u8; 3] {
    let i = ((y as u32 * p.width + x as u32) * 4) as usize;
    [p.data[i + 2], p.data[i + 1], p.data[i]]
}

/// How dark an area is, from 0 to 1.
fn dark(p: &Pixels, r: &RectF, scale: f32) -> f32 {
    let (mut sum, mut count) = (0.0, 0);
    for y in (r.top * scale) as u32..(r.bottom * scale) as u32 {
        for x in (r.left * scale) as u32..(r.right * scale) as u32 {
            sum += 1.0 - colour(p, x as f32, y as f32)[1] as f32 / 255.0;
            count += 1;
        }
    }
    sum / count.max(1) as f32
}

fn orders(count: usize) -> Vec<Order<'static>> {
    (0..count).map(|i| Order { from: Origin::Own(i), turn: 0, crop: None, marks: Some(Vec::new()) }).collect()
}

#[test]
fn a_page_is_read_where_it_is_seen() {
    let _alone = alone();
    let pdf = open(sample());
    assert_eq!(pdf.count(), 3);
    assert_eq!(pdf.sizes(), [(300.0, 400.0), (400.0, 300.0), (300.0, 400.0)]);
    for (index, words) in [(0, "Hola camión del norte"), (1, "SEGUNDA girada"), (2, "SECRETO 4321 final")] {
        let content = pdf.content(index);
        assert!(said(&content).starts_with(words), "{index}: {:?}", said(&content));
        // Where each letter is said to be, there is ink.
        let picture = drawn(&pdf, index, 2.0);
        let ink: Vec<f32> = content.letters.iter().take(words.chars().count()).filter(|l| l.letter != ' ').map(|l| dark(&picture, &l.area, 2.0)).collect();
        assert!(ink.iter().all(|d| *d > 0.04), "{index}: {ink:?}");
        let (w, h) = pdf.sizes()[index];
        assert!(content.letters.iter().all(|l| l.area.left >= 0.0 && l.area.right <= w && l.area.top >= 0.0 && l.area.bottom <= h));
    }
}

#[test]
fn links_go_to_pages_and_to_the_web_and_nowhere_else() {
    let _alone = alone();
    let pdf = open(sample());
    let links = pdf.content(0).links;
    let to: Vec<&Target> = links.iter().map(|l| &l.to).collect();
    assert_eq!(to, [&Target::Page(2, Some(50.0)), &Target::Address("https://velora.example/ayuda".into())], "a link to a program is not one");
    let outline = pdf.outline();
    assert_eq!((outline.len(), outline[0].title.as_str(), outline[0].to.clone()), (1, "Capítulo secreto", Some(Target::Page(2, Some(50.0)))));
    let about = pdf.about();
    assert_eq!(about.facts, [("Title", "Documento de prueba".to_owned()), ("Author", "Nadie".to_owned()), ("CreationDate", "2026-12-28 10:30".to_owned())]);
    assert!(!about.locked && about.may_change && !about.signed);
}

#[test]
fn a_form_is_filled_in_and_saved() {
    let _alone = alone();
    let pdf = open(sample());
    let at = (60.0, 400.0 - 212.0);
    let empty = drawn(&pdf, 0, 2.0);
    pdf.touch(0, &Touch::Down(at));
    pdf.touch(0, &Touch::Up(at));
    for c in "Añil 7".chars() {
        assert!(pdf.touch(0, &Touch::Letter(c as u32)).0, "{c}");
    }
    let check = (50.0, 400.0 - 170.0);
    pdf.touch(0, &Touch::Move(check));
    pdf.touch(0, &Touch::Down(check));
    pdf.touch(0, &Touch::Up(check));
    pdf.touch(0, &Touch::Leave);
    assert!(form_news().1, "nobody was told that it changed");
    let field = rect(40.0, 176.0, 100.0, 24.0);
    assert!(dark(&drawn(&pdf, 0, 2.0), &field, 2.0) > dark(&empty, &field, 2.0) + 0.01);
    let again = open(compose(Some(&pdf), &orders(3), &gfx()).unwrap());
    let value = again.page(0, |s| again.annotations(s.page).iter().find(|a| a.string("T") == "nombre").map(|a| a.string("V"))).flatten();
    assert_eq!(value.as_deref(), Some("Añil 7"));
    let box_now = again.page(0, |s| again.annotations(s.page).iter().find(|a| a.string("T") == "acepto").map(|a| (a.string("AS"), a.string("V")))).flatten();
    assert_ne!(box_now, Some(("Off".to_owned(), "Off".to_owned())), "the box was not checked");
    // The table of contents is still there.
    assert_eq!(again.outline().len(), 1);
}

#[test]
fn marks_are_written_as_others_can_see_them_and_come_back_as_they_were() {
    let _alone = alone();
    let gfx = gfx();
    // On a page that is turned and does not start at zero, where it is easiest to be wrong.
    for index in [0, 1] {
        let pdf = open(sample());
        let mut marks: Vec<Mark> = SHAPES
            .iter()
            .enumerate()
            .map(|(i, form)| {
                let (x, y) = (20.0 + (i % 4) as f32 * 65.0, 150.0 + (i / 4) as f32 * 60.0);
                Mark { to: (x + 50.0, y + 40.0), width: 4.0, fill: form.has_fill().then_some([0, 160, 0, 255]), ..Mark::new(*form, (x, y)) }
            })
            .collect();
        marks.push(Mark::on(Form::Highlight, &[rect(20.0, 20.0, 60.0, 14.0)], PENS[0].0));
        marks.push(Mark::on(Form::Underline, &[rect(100.0, 20.0, 60.0, 14.0)], RED));
        marks.push(Mark::drawn(Form::Sketch, &[vec![(200.0, 100.0), (230.0, 120.0), (270.0, 100.0)]]));
        let mut text = Mark { to: (150.0, 110.0), text: "Añadido ñandú".into(), line: Some([0, 0, 200, 255]), ..Mark::new(Form::Text, (20.0, 90.0)) };
        text.letters.size = 16.0;
        text.fit(&gfx);
        marks.push(text.clone());
        marks.push(Mark { to: (290.0, 270.0), line: Some(PENS[1].0), text: "Una nota".into(), ..Mark::new(Form::Note, (270.0, 250.0)) });
        let mut list = orders(3);
        list[index].marks = Some(marks.clone());
        let saved = compose(Some(&pdf), &list, &gfx).unwrap();
        assert!(saved.len() < 30_000, "only the letters that are used go in it: {}", saved.len());
        let again = open(saved.clone());
        assert_eq!(again.content(index).marks, marks);
        // Without what only Velora understands, as another program would see it.
        let other: Vec<u8> = {
            let mut data = saved;
            let places: Vec<usize> = data.windows(OWN.len()).enumerate().filter(|(_, w)| *w == OWN.as_bytes()).map(|(i, _)| i).collect();
            assert_eq!(places.len(), marks.len());
            places.iter().for_each(|p| data[*p..*p + OWN.len()].copy_from_slice(b"SomebodyMk"));
            data
        };
        let other = open(other);
        let content = other.content(index);
        assert!(content.marks.is_empty());
        let own: Vec<&Remark> = content.remarks.iter().filter(|r| r.text != "De otro programa").collect();
        assert_eq!(own.len(), marks.len());
        for (r, m) in own.iter().zip(&marks) {
            let (a, b) = (r.area, m.bounds());
            let far = [a.left - b.left, a.top - b.top, a.right - b.right, a.bottom - b.bottom].map(f32::abs).into_iter().fold(0.0, f32::max);
            assert!(far < 0.6, "{index} {:?}: {a:?} {b:?}", m.form);
        }
        // It looks the same painted here and drawn by the engine.
        let scale = 2.0;
        let theirs = drawn(&other, index, scale);
        let base = drawn(&open(sample()), index, scale);
        let picture = gfx.bitmap(&base).unwrap();
        let ours = gfx
            .offscreen(base.width, base.height, |c| {
                c.blit(&picture, 0.0, 0.0);
                crate::marks::paint_all(c, &gfx, Affine::scale(scale, scale), marks.iter().filter(|m| m.form != Form::Note))
            })
            .unwrap();
        let ours = gfx.read(&ours).unwrap();
        if let Some(folder) = std::env::var_os("VELORA_SHEETS") {
            for (name, p) in [("theirs", &theirs), ("ours", &ours)] {
                std::fs::write(std::path::Path::new(&folder).join(format!("marks-{index}-{name}.png")), gfx::png(&gfx.wic, p).unwrap()).unwrap();
            }
        }
        for m in marks.iter().filter(|m| m.form != Form::Note) {
            let r = crate::geometry::grown(&m.bounds(), 1.0);
            let (a, b) = (dark(&theirs, &r, scale), dark(&ours, &r, scale));
            assert!((a - b).abs() < 0.05, "{index} {:?}: {a} {b}", m.form);
            assert!(m.form == Form::Highlight || a > 0.03, "{index} {:?} is not there", m.form);
        }
        // The text can be found, not only seen.
        let inside = colour(&theirs, 25.0 * scale, 27.0 * scale);
        assert!(inside[2] < 140 && inside[0] > 200, "highlighted: {inside:?}");
    }
}

#[test]
fn marks_that_nobody_touches_stay_whether_they_are_looked_at_or_not() {
    let _alone = alone();
    let gfx = gfx();
    let mark = Mark { to: (90.0, 90.0), ..Mark::new(Form::Oval, (20.0, 20.0)) };
    let mut list = orders(3);
    list[0].marks = Some(vec![mark.clone()]);
    list[2].marks = Some(vec![mark.clone()]);
    let pdf = open(compose(Some(&open(sample())), &list, &gfx).unwrap());
    // Only the first one is looked at, and only the last one is turned.
    pdf.content(0);
    let mut list = orders(3);
    list.iter_mut().for_each(|o| o.marks = None);
    list[2].turn = 1;
    let again = open(compose(Some(&pdf), &list, &gfx).unwrap());
    assert_eq!([0, 1, 2].map(|i| again.content(i).marks.len()), [1, 0, 1]);
    assert_eq!(again.content(0).marks[0], mark);
    assert_eq!(again.content(0).fields.len(), 2);
}

#[test]
fn what_others_wrote_can_be_deleted_and_brought_back() {
    let _alone = alone();
    let pdf = open(sample());
    let remarks = pdf.content(0).remarks;
    assert_eq!((remarks.len(), remarks[0].text.as_str(), remarks[0].form()), (1, "De otro programa", Some(Form::Highlight)));
    let middle = |pdf: &Pdf| colour(&drawn(pdf, 0, 1.0), 90.0, 400.0 - 105.0);
    let before = middle(&pdf);
    assert!(before[2] < 150, "{before:?}");
    pdf.dress(0, &HashMap::from([(remarks[0].index, Change::Gone)]));
    assert_eq!(middle(&pdf), [255; 3]);
    let without = open(compose(Some(&pdf), &orders(3), &gfx()).unwrap());
    assert!(without.content(0).remarks.is_empty());
    pdf.dress(0, &HashMap::from([(remarks[0].index, Change::Tint([0, 200, 255, 255]))]));
    let blue = middle(&pdf);
    assert!(blue[0] < 60 && blue[2] > 240, "{blue:?}");
    // The one it had is still known, to go back to it.
    assert_eq!(pdf.content(0).remarks[0].tint, Some([255, 229, 76, 255]));
    pdf.dress(0, &HashMap::new());
    let after = middle(&pdf);
    assert!(before.iter().zip(after).all(|(a, b)| a.abs_diff(b) < 12), "{before:?} {after:?}");
}

#[test]
fn pages_go_in_any_order_with_others_among_them() {
    let _alone = alone();
    let gfx = gfx();
    let (pdf, other) = (open(sample()), open(sample()));
    let red = Arc::new(Pixels { width: 40, height: 20, data: [0, 0, 255, 255].repeat(800) });
    let jpg = Arc::new(gfx::jpg(&gfx.wic, &red, 0.95).unwrap());
    let order = |from, turn| Order { from, turn, crop: None, marks: Some(Vec::new()) };
    let list = [
        order(Origin::Own(2), 0),
        order(Origin::Blank((200.0, 100.0)), 0),
        order(Origin::Own(0), 1),
        order(Origin::Other(&other, 1), 0),
        order(Origin::Picture(Print::Jpg(jpg), (80.0, 40.0)), 0),
        order(Origin::Picture(Print::Pixels(red), (80.0, 40.0)), 1),
        order(Origin::Own(0), 0),
    ];
    let out = open(compose(Some(&pdf), &list, &gfx).unwrap());
    let words: Vec<String> = (0..out.count()).map(|i| said(&out.content(i)).chars().take(7).collect()).collect();
    // One that is turned may be read from another side.
    assert!(said(&out.content(2)).contains("Hola ca"));
    assert_eq!([&words[..2], &words[3..]].concat(), ["SECRETO", "", "SEGUNDA", "", "", "Hola ca"]);
    assert_eq!(out.sizes(), [(300.0, 400.0), (200.0, 100.0), (400.0, 300.0), (400.0, 300.0), (80.0, 40.0), (40.0, 80.0), (300.0, 400.0)]);
    for i in [4, 5] {
        let c = colour(&drawn(&out, i, 1.0), 20.0, 20.0);
        assert!(c[0] > 245 && c[1] < 12, "{i}: {c:?}");
    }
    // The page that the table of contents leads to has moved, and it still leads there.
    assert_eq!(out.outline()[0].to.as_ref().map(|t| matches!(t, Target::Page(0, _))), Some(true));
    // And one with nothing of its own.
    let list = [order(Origin::Other(&other, 2), 0), order(Origin::Blank((50.0, 60.0)), 0)];
    let out = open(compose(None, &list, &gfx).unwrap());
    assert_eq!((out.count(), said(&out.content(0)).starts_with("SECRETO")), (2, true));
}

#[test]
fn a_crop_leaves_only_that_part_to_be_seen() {
    let _alone = alone();
    let pdf = open(sample());
    let first = pdf.content(1).letters[0].area;
    let crop = crate::geometry::grown(&first, 10.0);
    let mut list = orders(3);
    (list[1].crop, list[1].turn) = (Some(crop), 1);
    let out = open(compose(Some(&pdf), &list, &gfx()).unwrap());
    let (w, h) = out.sizes()[1];
    let expected = size(&crop);
    assert!((w - expected.1).abs() < 0.5 && (h - expected.0).abs() < 0.5, "{w} {h} {expected:?}");
    let letter = out.content(1).letters.iter().find(|l| l.letter == 'S').unwrap().area;
    assert!(letter.left > 5.0 && letter.right < w - 5.0 && letter.top > 5.0 && letter.bottom < h - 5.0, "{letter:?}");
}

#[test]
fn what_is_hidden_is_not_in_the_file_any_more() {
    let _alone = alone();
    let pdf = open(sample());
    let letters = pdf.content(2).letters;
    let secret = letters[..12].iter().fold(letters[0].area, |a, b| crate::geometry::joined(&a, &b.area));
    let mut list = orders(3);
    let mut hiding = Mark { to: (secret.right, secret.bottom), ..Mark::new(Form::Redact, (secret.left, secret.top)) };
    hiding.shift(0.0, 0.0);
    list[2].marks = Some(vec![hiding]);
    let data = compose(Some(&pdf), &list, &gfx()).unwrap();
    let has = |data: &[u8], what: &str| data.windows(what.len()).any(|w| w == what.as_bytes());
    assert!(has(&sample(), "SECRETO 4321"));
    assert!(!has(&data, "SECRETO") && !has(&data, "4321"), "it is still inside");
    let out = open(data);
    assert_eq!(out.sizes(), pdf.sizes());
    assert!(out.content(2).letters.is_empty() && out.content(2).marks.is_empty());
    let picture = drawn(&out, 2, 2.0);
    assert!(dark(&picture, &crate::geometry::grown(&secret, -1.0), 2.0) > 0.97);
    // The rest of the page can still be read.
    let rest = letters.iter().find(|l| l.letter == 'q').unwrap().area;
    assert!(dark(&picture, &rest, 2.0) > 0.05);
    assert_eq!(out.outline().len(), 1);
}

#[test]
fn a_drawing_can_be_left_half_way() {
    let _alone = alone();
    let pdf = open(sample());
    assert!(pdf.draw(0, 0, (600, 800), (0, 0), (600, 800), true, &|| true).is_none());
    // And a part is the same as that part of the whole.
    let whole = drawn(&pdf, 0, 2.0);
    let part = pdf.draw(0, 0, (600, 800), (60, 80), (200, 100), false, &|| false).unwrap();
    assert!((0..200 * 100).all(|i| part.data[i * 4 + 1] == whole.data[(((i / 200 + 80) * 600 + i % 200 + 60) * 4) + 1]));
    let turned = pdf.draw(0, 1, (800, 600), (0, 0), (800, 600), false, &|| false).unwrap();
    assert!((colour(&turned, 700.0, 100.0)[0] as i32 - colour(&whole, 100.0, 99.0)[0] as i32).abs() < 40);
}

#[test]
fn damaged_files_are_refused() {
    let _alone = alone();
    for data in [Vec::new(), b"%PDF-1.7 nothing".to_vec(), vec![0; 5000]] {
        assert_eq!(Pdf::open(Arc::new(data), None).err(), Some(Refusal::Damaged));
    }
}

#[test]
fn dates_are_written_as_people_do() {
    assert_eq!(date("D:20261228103015-06'00'"), "2026-12-28 10:30");
    assert_eq!((date("D:2026"), date("ayer")), ("2026-01-01".into(), "ayer".into()));
}
