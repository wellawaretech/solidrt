declare module "flux:fs" {
  type DirEntry = {
    name: string
    type: "file" | "directory" | "symlink" | "other"
    /** What opens the entry: `file(path)` or `dir(path)`. */
    path: string
  }

  type FileStat = {
    size: number
    type: string
    mtime?: number
  }

  type FluxFile = {
    /**
     * Where the file is: the path it was opened with, or on Android the
     * `content://` URI a dialog picked. Store it and `file(path)` opens the
     * same file later.
     */
    path: string
    /**
     * The name to show for it: the file name of a path; on Android, the
     * provider's display name of a picked document.
     */
    name: string
    /** Read the whole file as UTF-8 text (a BOM removed, U+FFFD for an invalid sequence). */
    text(): Promise<string>
    /** Read the whole file as raw bytes. */
    bytes(): Promise<Uint8Array>
    /** Read the whole file as an ArrayBuffer. */
    arrayBuffer(): Promise<ArrayBuffer>
    /** Read and parse the file as JSON. */
    json(): Promise<any>
    /** Resolve to whether the file exists. */
    exists(): Promise<boolean>
    /** Resolve to the file's metadata (size, type, mtime). */
    stat(): Promise<FileStat>
    /**
     * Resolve to a `File` over the file as it is now: its `name`, its
     * modification time as `lastModified` (now where the platform has
     * none) and `options.type` as its type (default ""; no type is guessed
     * from the name). The bytes are not read here: they are read when the
     * File is read, uploaded, served or written to another file, without
     * passing through JS. A read after the file changed (another size or
     * modification time, or the file gone) rejects with a
     * "NotReadableError" `DOMException`. Rejects when the path is no file.
     */
    blob(options?: { type?: string }): Promise<File>
    /**
     * Read exactly `length` bytes starting at byte `offset`. A range extending
     * past end-of-file rejects rather than short-reading; clamp against
     * `stat()` size first.
     */
    read(offset: number, length: number): Promise<Uint8Array>
    /**
     * Write `data`, replacing any existing contents. In place by default:
     * a crash mid-write leaves a truncated file. With `atomic`, the bytes go
     * to a temporary file beside the target that is renamed over it, so a
     * reader (and a crash) sees the old file or the new one, never a
     * half-written one; what a user's document wants. The target of a
     * symlink is replaced (the link stays), and it keeps its permissions;
     * a symlink to a missing file creates that file, as a write in place
     * does. A read-only file: in place, the write rejects (the OS will not
     * open it for writing); with `atomic` it is replaced, as `rename`
     * replaces it, and stays read-only. On Windows 10 before version 1809,
     * or on a file system without the one-call rename, its read-only flag
     * is cleared for the moment of the rename: a crash in that moment
     * leaves the old file whole but writable.
     * On a `content://` document (Android) there is no rename, so `atomic`
     * writes in place.
     *
     * With `private`, only the user this program runs as can read the file:
     * what a private key or a token wants. A new file is private from the
     * start, an existing one before the data goes in. The write rejects,
     * and an existing file keeps its contents, when the file belongs to
     * another user (who could open it up again; with `atomic` a new file
     * takes its place), when it is no regular file, and on a file system
     * that keeps no permissions (FAT, the shared storage of Android). A
     * write that fails leaves no new file behind.
     * On Unix the file has the mode 0600, on macOS and iOS without an
     * access list. On Windows its access list holds the user alone and
     * takes nothing from the folder. An administrator can still reach it.
     * A program that had the file open before the write can read on; with
     * `atomic` it keeps the old file. With `atomic` the temporary file is
     * private too, and the permissions of the replaced file, a read-only
     * flag among them, are not kept. A `content://` document rejects: its
     * provider decides who reads it.
     *
     * A `Blob` is copied to the file in chunks, never through JS: a File
     * from `blob()` is a copy from file to file. Before the file is cut,
     * every File in the Blob is checked: one whose file changed rejects
     * with a "NotReadableError" `DOMException` and leaves this file as it
     * was. The Files that may read this file are read into memory first,
     * at most 64 MiB of them: a File of this file itself (through any path
     * or link to it) and every File of a `content://` document (two
     * locations can name one document). More rejects before the file is
     * touched (use `atomic`, which copies any size). The other Files
     * stream: in place, a source that changes during the copy cuts this
     * file short; use `atomic` where that matters.
     */
    write(
      data: string | Uint8Array | Blob,
      options?: { atomic?: boolean; private?: boolean },
    ): Promise<void>
    /**
     * Append `data` to the end of the file, creating it if missing; a
     * `Blob` as `write` copies it in place. Every File in it is checked
     * first, so one whose file changed appends nothing; the Files that may
     * read this file (as `write` says) are read first, at most 64 MiB of
     * them, so a File of this file itself appends the file as it was.
     */
    append(data: string | Uint8Array | Blob): Promise<void>
    /** Remove the file. A missing file is not an error, and a missing
     * `content://` document neither. */
    remove(): Promise<void>
    /**
     * Move the file to `to` (the OS rename: an existing target is replaced,
     * a read-only one too on every platform, a missing source rejects, a
     * move across filesystems rejects rather than copying, and `to`'s
     * parent directories are not created). The atomic-write step: write a
     * temporary file, then rename it over the real one. This handle keeps
     * its old `path`; open the new one with `file(to)`.
     */
    rename(to: string): Promise<void>
  }

  /**
   * One change under a watched directory. `path` is the absolute path of the
   * entry. `rename` names the path a file now has (the target of a rename:
   * an editor's atomic save shows up as one); the old name of a rename
   * arrives as `remove`.
   */
  type WatchEvent = {
    kind: "create" | "modify" | "remove" | "rename"
    path: string
  }

  type WatchOptions = {
    /** Watch the whole tree below the directory too. Default false. */
    recursive?: boolean
  }

  type FluxDir = {
    /** Where the directory is (see `FluxFile.path`). */
    path: string
    /** The name to show for it (see `FluxFile.name`). */
    name: string
    /** List the directory's immediate entries (non-recursive). */
    entries(): Promise<DirEntry[]>
    /** Resolve to whether the directory exists. */
    exists(): Promise<boolean>
    /**
     * Create the directory, including any missing parents. Succeeds if it
     * already exists.
     */
    create(): Promise<void>
    /**
     * Watch the directory for changes, calling `callback` for each one.
     * Events are raw and undebounced: one save usually arrives as several,
     * so coalesce them yourself. The watch keeps the process alive until the
     * returned function is called. Throws if the directory does not exist.
     */
    watch(callback: (event: WatchEvent) => void, options?: WatchOptions): () => void
  }

  /**
   * Reference a file by path. Lazy: no I/O happens until a method is called.
   *
   * Relative paths resolve against the process cwd, which in a SolidRT app
   * is the app's per-app persistent storage folder (kept across updates), so
   * `flux.file("notes.json")` is the app's own durable file. Exception: in a
   * SolidRT app running an installed version, paths under `assets/` resolve
   * read-only into that version's immutable assets tree (writes there error).
   *
   * @param path  Path to the file.
   */
  export function file(path: string): FluxFile
  /**
   * Reference a directory by path. Lazy: no I/O happens until a method is
   * called.
   *
   * @param path  Path to the directory.
   */
  export function dir(path: string): FluxDir
  /**
   * The canonical absolute path: symlinks resolved, `.`/`..` collapsed, the
   * spelling the OS reports (no `\\?\` prefix on Windows). Rejects if the
   * path does not exist.
   *
   * @param path  Path to a file or directory.
   */
  export function realpath(path: string): Promise<string>
  /**
   * Move a file or directory from `from` to `to`. The OS rename: an existing
   * target is replaced (a read-only file too, on every platform), a missing
   * source rejects (nothing moved), and a move across filesystems rejects
   * rather than falling back to a copy. Parent directories of `to` are not
   * created.
   *
   * @param from  Path of the file or directory to move.
   * @param to    Path it should have afterwards.
   */
  export function rename(from: string, to: string): Promise<void>
  /**
   * Remove a file, a symlink or, with `recursive`, a directory and
   * everything below it: Node's `fs.rm`. A symlink is removed itself,
   * never what it points to, and a recursive removal follows no symlink
   * below the path either. Rejects on a missing path unless `force`, and
   * on a directory without `recursive` (the directory stays). A file below
   * that cannot be removed rejects the call and leaves the rest; there is
   * no retry (Node's `maxRetries` and `retryDelay` are left out).
   * `file(path).remove()` is the one-file form, which takes a missing file
   * as removed. A `content://` document (Android) is removed by its
   * provider under the same rules: a missing one rejects unless `force`,
   * and a folder needs `recursive` (the provider removes what it holds).
   * Every rejection's message starts `rm <path>: `.
   *
   * @param path  Path of the file, link or directory to remove.
   *
   * @example
   * await rm("build", { recursive: true, force: true })
   */
  export function rm(path: string, options?: { recursive?: boolean; force?: boolean }): Promise<void>
  /**
   * The files whose path matches the glob `pattern`, sorted: Node's
   * `fs.glob`, as a promise of the whole list. The pattern language is
   * `matchesGlob`'s (flux:path), and the two agree: a file is listed
   * exactly when its path matches. Files only; a directory is walked and
   * never listed, so an empty list means no file matches.
   *
   * Each path is given as seen from `cwd`. Without `cwd` the pattern stands
   * against the process cwd like any relative path, and in a SolidRT app
   * running an installed version a pattern that starts in `assets/` lists
   * that version's assets. With `cwd` it is that directory as the OS has
   * it.
   *
   * Throws on a malformed pattern. Rejects when a directory on the way
   * cannot be read.
   *
   * @param pattern  The glob pattern, written with "/".
   *
   * @example
   * let textures = await glob("assets/textures/*.png")
   */
  export function glob(pattern: string, options?: { cwd?: string }): Promise<string[]>
}
