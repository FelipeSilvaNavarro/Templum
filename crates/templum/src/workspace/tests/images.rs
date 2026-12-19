//! Image blocks: Ctrl+V on the canvas pastes the clipboard's image as a block, a terminal keeps its
//! own paste, and the block comes back from the canvas file (docs/specs/image-blocks.md).

use super::*;
use crate::session::{ImageItem, Item};
use crate::workspace::{Body, Drag};
use templum_canvas::Size;

/// A real 30 x 20 PNG, all red: GPUI decodes it.
const PNG: [u8; 90] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 30, 0, 0, 0, 20, 8, 2,
    0, 0, 0, 21, 201, 26, 147, 0, 0, 0, 33, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 64, 35,
    68, 43, 115, 71, 141, 30, 53, 122, 212, 232, 81, 163, 71, 141, 30, 53, 154, 166, 70, 3, 0, 84,
    149, 85, 199, 28, 97, 86, 132, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn screenshot() -> gpui_kit::ClipboardItem {
    gpui_kit::ClipboardItem::from(gpui_kit::Image::from_bytes(
        gpui_kit::ImageFormat::Png,
        PNG.to_vec(),
    ))
}

/// The image blocks of the shown workspace: (block, its file, its rect).
fn images(ws: &Entity<Workspace>, cx: &mut TestAppContext) -> Vec<(BlockId, String, Rect)> {
    ws.read_with(cx, |ws, _| {
        ws.space
            .canvas
            .blocks()
            .iter()
            .filter_map(|b| match &ws.space.blocks[&b.id] {
                Body::Image(i) => Some((b.id, i.file.clone(), b.rect)),
                _ => None,
            })
            .collect()
    })
}

#[gpui_kit::test]
fn ctrl_v_on_the_canvas_pastes_a_screenshot_as_an_image_block(cx: &mut TestAppContext) {
    no_motion(cx);
    let data = tempfile::tempdir().unwrap();
    let (handle, ws) = open_in(cx, None, Some(data.path().to_path_buf()));
    cx.write_to_clipboard(screenshot());
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, _| ws.space.focused = None);
        window.press(PASTE, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let found = images(&ws, cx);
    assert_eq!(found.len(), 1, "one image block");
    let (id, file, rect) = found[0].clone();
    // Its natural size, in its frame.
    assert_eq!(
        rect.size(),
        crate::images::block_size(Size::new(30.0, 20.0))
    );
    assert_eq!(
        std::fs::read(crate::images::dir(data.path()).join(&file)).unwrap(),
        PNG
    );
    ws.read_with(cx, |ws, cx| {
        assert_eq!(ws.space.selected, [id], "the pasted block is selected");
        let (kind, _, _) = ws.about(&ws.space.blocks[&id], cx);
        assert_eq!(kind, "image", "agents and the API see its kind");
    });
    // It is saved as an image item, and comes back from it.
    let item = ws.read_with(cx, |ws, _| ws.space.blocks[&id].item(rect));
    assert_eq!(
        item,
        Item::Image(ImageItem {
            uid: String::new(),
            rect: rect.into(),
            file: file.clone()
        })
    );
    // One Ctrl+Z takes it away.
    cx.update_window(handle, |_, window, cx| window.press(UNDO, cx))
        .unwrap();
    assert!(images(&ws, cx).is_empty());
}

#[gpui_kit::test]
fn a_focused_terminal_keeps_its_own_paste(cx: &mut TestAppContext) {
    no_motion(cx);
    let data = tempfile::tempdir().unwrap();
    let (handle, ws) = open_in(cx, None, Some(data.path().to_path_buf()));
    let terminal = first_id(&ws, cx);
    cx.write_to_clipboard(screenshot());
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, cx| ws.focus_block(terminal, window, cx));
        window.press(PASTE, cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(images(&ws, cx).is_empty());
}

#[gpui_kit::test]
fn an_image_block_comes_back_and_the_images_no_block_shows_are_swept(cx: &mut TestAppContext) {
    let data = tempfile::tempdir().unwrap();
    let folder = crate::images::dir(data.path());
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("kept.png"), PNG).unwrap();
    std::fs::write(folder.join("orphan.png"), PNG).unwrap();
    write_canvas(
        data.path(),
        r#"{"version":1,"camera":{"x":0,"y":0,"zoom":1},"items":[
              {"kind":"image","rect":{"x":10,"y":20,"w":300,"h":200},"file":"kept.png"},
              {"kind":"image","rect":{"x":400,"y":20,"w":300,"h":200},"file":"../escape.png"}]}"#,
    );
    let (_, ws) = open_in(cx, None, Some(data.path().to_path_buf()));
    let found = images(&ws, cx);
    assert_eq!(
        found.len(),
        1,
        "a name that climbs out of the folder is dropped"
    );
    assert_eq!(found[0].1, "kept.png");
    assert_eq!(found[0].2, Rect::new(10.0, 20.0, 300.0, 200.0));
    assert!(folder.join("kept.png").exists());
    assert!(!folder.join("orphan.png").exists(), "swept at start");
}

#[gpui_kit::test]
fn a_canvas_that_cant_be_read_sweeps_no_image(cx: &mut TestAppContext) {
    let data = tempfile::tempdir().unwrap();
    let folder = crate::images::dir(data.path());
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("maybe.png"), PNG).unwrap();
    write_canvas(data.path(), "not a canvas");
    open_in(cx, None, Some(data.path().to_path_buf()));
    assert!(
        folder.join("maybe.png").exists(),
        "the canvas set aside may name it"
    );
}

#[gpui_kit::test]
fn copied_files_paste_in_a_row_and_a_broken_one_is_told(cx: &mut TestAppContext) {
    no_motion(cx);
    let data = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let path = |name: &str| files.path().join(name);
    let mut other = PNG.to_vec();
    other.push(0);
    std::fs::write(path("a.png"), PNG).unwrap();
    std::fs::write(path("b.png"), other).unwrap();
    std::fs::write(path("broken.png"), b"not a png").unwrap();
    let (handle, ws) = open_in(cx, None, Some(data.path().to_path_buf()));
    let text = ["a.png", "broken.png", "b.png"]
        .map(|n| path(n).display().to_string())
        .join("\n");
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
    let told = notification_count(handle, cx);
    cx.update_window(handle, |_, window, cx| {
        ws.update(cx, |ws, _| ws.space.focused = None);
        window.press(PASTE, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let found = images(&ws, cx);
    assert_eq!(found.len(), 2, "the broken one makes no block");
    assert!(found[0].2.right() < found[1].2.x, "side by side");
    assert_eq!(found[0].2.y, found[1].2.y);
    assert_eq!(notification_count(handle, cx), told + 1);
    // One step of Ctrl+Z for both.
    cx.update_window(handle, |_, window, cx| window.press(UNDO, cx))
        .unwrap();
    assert!(images(&ws, cx).is_empty());
}

#[gpui_kit::test]
fn an_image_is_resized_at_its_shape_and_other_blocks_freely(cx: &mut TestAppContext) {
    use templum_canvas::{Edges, Gesture};
    no_motion(cx);
    let data = tempfile::tempdir().unwrap();
    let (handle, ws) = open_in(cx, None, Some(data.path().to_path_buf()));
    let terminal = first_id(&ws, cx);
    let item = Item::Image(ImageItem {
        uid: String::new(),
        rect: Rect::new(0.0, 0.0, 312.0, 190.0).into(),
        file: "a.png".into(),
    });
    let image = cx
        .update_window(handle, |_, window, cx| {
            ws.update(cx, |ws, cx| ws.add_saved(&item, window, cx).unwrap())
        })
        .unwrap();
    let ratio = |id, cx: &mut TestAppContext| {
        ws.update(cx, |ws, _| {
            ws.begin_resize(id, Edges::RIGHT, gpui_kit::point(px(0.0), px(0.0)));
            match ws.drag.take() {
                Some(Drag::Canvas(Gesture::Resize { ratio, .. })) => ratio,
                _ => panic!("no resize"),
            }
        })
    };
    // 300 x 150 inside the header and the padding.
    assert_eq!(ratio(image, cx), Some(2.0));
    assert_eq!(ratio(terminal, cx), None);
}
