# Image blocks

- **Date:** 2026-12-19
- **Status:** Implemented
- **Builds on:** [cockpit.md](cockpit.md) (blocks by kind), [kanban.md](kanban.md) (attachments),
  [design-system.md](design-system.md#blocks-continuous-card) and [level-of-detail.md](level-of-detail.md)

## Goal

Ctrl+V on the canvas puts the clipboard's image there as a block: a screenshot beside the terminal it is about, a
mockup beside the agent that builds it.

**Success criteria**

1. With the keyboard on the canvas, Ctrl+V (Cmd+V on macOS) with an image on the clipboard makes an image block
   where the pointer is.
2. With the keyboard in a terminal, a note or any field, Ctrl+V does what it did before. The pointer moved over a
   terminal gives it the keyboard when the settings say so, so there the paste is the terminal's.
3. The block moves, resizes, is selected, copied, closed and undone like any other, and comes back after a restart.

## What pastes

| On the clipboard | On the canvas |
|---|---|
| Blocks Templum copied | The blocks, as before |
| An image (a screenshot, an image copied in a browser), with no words beside it | One image block |
| Files copied in a file manager: the files, or only paths and `file://` links, one per line | One image block for each PNG, JPG, GIF, WebP or BMP among them, in a row |
| Anything else, text with words included | Nothing |

- A file is copied into Templum's data: moving or deleting the original changes nothing.
- The limit is 50 MB an image, as for a card's attachment. One that is bigger, can't be read or can't be decoded
  makes no block, and a notification says why; the others still come.
- Reading, decoding and writing happen off the UI thread. If another workspace is shown before they end, nothing is
  pasted.

## The block

- **Place:** centered on the pointer when it is over the canvas, else on the view's center, over what is there. The
  new blocks are selected, and one Ctrl+Z takes them all away.
- **Size:** one world unit a pixel, scaled down to fit 800 × 600 (`images::FIT`), never up, plus the block's header and
  padding; at least 80 × 80 (`images::MIN`).
- **Look:** the standard card, titled "Image"; the image whole inside it (`ObjectFit::Contain`). When its file is gone
  or can't be drawn, the image icon (24, `title_dim`) in the middle.
- **Resize:** the content keeps its shape (`Gesture::keeping_ratio`, in `templum-canvas`). A side takes the other
  dimension along, a corner follows the edge that went further, and the opposite edges stay put. It doesn't snap: a
  snap on one edge would break the shape.
- **Grid mode** gives it a tile like any block's; the image stays whole inside.
- **Far away** it stays drawn down to the Shape level: an image has no text that becomes unreadable.
- **Menu:** what every block has.

## Where it is kept

- The canvas file's item is `{"kind": "image", "uid", "rect", "file"}`. `file` is a name in `<data>/images/`, never a
  path: an item whose name isn't one plain file name is dropped.
- A file is named by its bytes' hash and length, so the same image pasted twice, and a copied block, share one file.
  It is written under a temporary name and renamed.
- Closing a block leaves its file, so Ctrl+Z can bring it back. The next start deletes the files no canvas names,
  stopped workspaces included, and only when every canvas and the workspace list were read cleanly.
- A Templum from before image blocks can't read a canvas that has one: it sets the file aside as `.bak`, as with any
  kind it doesn't know.

## Agents, the API and mirrors

- `list_blocks`, `overview` and the API's state give the block as kind `image`, title "Image", with its rect;
  `move_block` and `close_block` work on it. There is no tool that makes one or reads its picture.
- A mirrored workspace shows a card in its place, and an image isn't pasted on a mirror.

## Testing

- `templum-canvas`, `gesture.rs`: `a_resize_keeping_the_ratio_drags_the_other_side_along`.
- `images.rs`: what the clipboard gives, the limits, one file per image, the size, the sweep.
- `workspace/tests/images.rs`: the paste, its undo, the terminal's own paste, files, a refused image, the resize, the
  restart and the sweep.
