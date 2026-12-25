---
title: sdl3 dialog callback data leaks per dialog and is typed without Send
description: sdl3::dialog boxed its callback data with Box::into_raw and never freed it, one leak per dialog shown, and DialogCallback was Box<dyn Fn> without Send although SDL may invoke it from another thread; fixed in sdl3 0.22.0 (sdl3-rs#488), so our pin carries the fix.
created: 2026-10-15
status: resolved
project: sdl3 (Rust bindings, github.com/vhspace/sdl3-rs)
versions: sdl3 0.18.4 through 0.21.0; fixed in 0.22.0 (2026-11-02) and later, our pin included
link: https://github.com/vhspace/sdl3-rs/pull/488
---

# sdl3 dialog callback data leaks per dialog and is typed without Send

## Upstream outcome

Fixed by sdl3-rs#488 ("fix(dialog)!: make the dialog callback Send and stop
leaking or dangling its data", merged 2026-11-01, by someone else), first
released in sdl3 0.22.0. `DialogCallback` is now
`Box<dyn FnOnce(..) + Send>`, the trampoline takes the data back with
`Box::from_raw`, and the filter array lives in the callback data until the
callback runs. Read in the 0.23.0 source on 2026-12-25.

Nothing of ours waits on it: ore's dialogs (`ore/src/dialog/desktop.rs`)
call SDL's dialog functions directly, because the crate's safe wrappers take
a `&sdl3::video::Window` for the parent and ore has only the raw handle.
ore frees its own callback data, as the fix does.

## The bug, as it was

`sdl3::dialog` (`show_open_file_dialog`, `show_save_file_dialog`,
`show_open_folder_dialog`, sdl3 0.18.4 `src/sdl3/dialog.rs`) handed SDL a
`DialogCallbackData` through `Box::into_raw` (the `callback_data_ptr!`
macro) and the `extern "C"` trampoline never reclaimed it: the box, the
boxed `DialogCallback` and the filter `CString`s leaked once per dialog
shown. Small per dialog, unbounded over a session.

`DialogCallback` was `Box<dyn Fn(Result<Vec<PathBuf>, DialogError>,
Option<DialogFileFilter>)>`, neither `Send` nor `FnOnce`, while SDL's
documentation for `SDL_ShowOpenFileDialog` says the callback may be invoked
from a different thread than the caller's (the Windows backend runs the
dialog on a thread of its own). A closure holding a `!Send` value compiled
and was then called off-thread.
