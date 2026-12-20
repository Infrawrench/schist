# The Gallery

Half Picasa, half Lightroom: Schist can watch folders of photos and show
them as a browsable gallery, with the editor one double-click away. It is
a desktop feature — a browser tab has no folders to watch and no cameras
to mount, so the whole subsystem is compiled out of the web build and its
menu entries with it.

The gallery also supports [Schist Cloud](cloud.md): choose **Sign into Schist
Cloud…**, with `schist.app` prefilled, to browse remote folders and buckets,
search their live contents, upload local folders and edit collaboratively.

## Boot

A launch with nothing to open lands in the gallery, empty or not — as
Picasa boots into its library. An empty one is the app's welcome
screen, since a fresh Schist has no other: it says hello and offers
all four ways in — Add Folder… and Import from Camera… to fill the
gallery, Open… and New File… to go straight to a document — and the
top strip carries the last two at every other moment too. Opening a document from the shell (`schist file.psd`),
from Finder, or recovering unsaved work from a crash all win over the
gallery: the editor is where a document lives. Closing the last tab
returns to the gallery exactly as it was left — search, selection,
filters and grouping are session state on the library, so leaving for
the editor and coming back loses nothing until the app closes.

File ▸ New (⌘N, anywhere) opens the preset picker — one card per common
size, a click creates the document on the spot, Custom… opens the full
dialog. Recently opened files live under File ▸ Open Recent, in both
the editor's and the gallery's menus.

A folder dropped on the window is a question rather than a file:
**Add to Gallery** (the default — the folders are watched in place,
nothing copied) or open what is inside as tabs. The dialog says how
many images a scan found, sub-folders included, and the tab route is
capped at a hundred so a dropped camera roll cannot open five thousand
tabs; loose image files dropped alongside open as they always did.

## Photo metadata

Right-click selected photos and choose **Photo metadata** to edit keywords,
captions, copyright, capture times, or GPS in portable XMP sidecars. Batches
change only selected fields and support per-photo time shifts. Search, dates,
and map grouping use the saved values; originals stay untouched. See
[Photo metadata and XMP sidecars](photo-metadata.md) for formats, backups, and
interchange behavior.

## The view

`View ▸ Browse Gallery` (⌘⇧G / Ctrl+Shift+G, or File ▸ Browse Gallery…)
opens it from anywhere; the same key closes it again. While it is up the
menu bar swaps to the gallery's own menus — on macOS the system bar, in
the window elsewhere, both built from the same description.

The toolbar groups import and capture controls on the left, search in the
middle, and settings and file actions on the right. In narrow windows, hover
over an icon to see its label. On a phone, tap **⋯** to reach more actions.

Select a thumbnail to see its filename and the blue **Edit** button at the
bottom left. The tray also shows the photo count and thumbnail-size slider.
The grid and sidebar follow the light or dark theme. On macOS the gallery
background defaults to 83% opacity. Photos stay opaque.

The sidebar's **Group by** chips arrange the grid three ways — **Date**
(the default: capture months, newest first, from EXIF DateTimeOriginal
with the file's own clock as fallback), **Folder** (the directories
scanning found), and **Place** (the nearest gazetteer city to each
photo's EXIF position; the largest within 60 km, so a Manhattan photo
groups under "New York City" rather than a neighbourhood). The choice
persists, the folder list keeps filtering in every mode, and the
content filter applies whatever the grouping. Capture time, position
and city are read in one EXIF pass per photo and cached beside the
thumbnail (`.meta`).

The sidebar's **World Map** view plots photos with EXIF GPS locations
on a worldwide OpenStreetMap, with a small photo preview inside each
pin. The full-world overview keeps map tiles and labels proportional;
the map repeats horizontally to fill wider panels without cropping continents. Drag to pan, scroll
or use **− / +** to zoom, and **Reset view** to restore the starting view.
Nearby photos share a pin with a count; clicking it
opens a strip of all its photos, including photos taken at exactly the
same spot. Right-click a marker to add all its photos to an existing
bucket or a new named bucket; this uses the marker’s photos regardless
of the current selection. Double-click a photo to edit it. **Photos** returns to the
grid. Both views follow the same folder, bucket, search, map and content
filters. Exactly **0,0** is treated as missing GPS, including in cached metadata.
Photos without GPS are counted above the map; locations appear
as background indexing finishes. Map tiles use the existing disk cache
and need an internet connection when first viewed. This map keeps its
own camera, independent of the import and map-filter boundary.

**Map filter** (sidebar, or Gallery ▸ Map Filter…) opens the same
navigable map as the import dialog: draw a boundary (or jump to a
preset) and Apply, and the grid shows only photos whose EXIF position
falls inside it — everywhere: every grouping, the search results, the
counts. It lasts for the session (a fresh launch starts unfiltered)
and announces itself while on: a blue "Map filter: <place> ✕" banner
in the top strip (click to edit, ✕ to turn off) and a lit sidebar
chip. Applying with nothing drawn turns it off; the boundary is shared
with the import dialog, so what you import by is one Apply from what
you browse by.

⌘-wheel over the grid (Ctrl-wheel on Linux and Windows) resizes the
thumbnails, up for bigger, the same gesture that zooms a canvas; the
tray's slider shows where it landed. The grid has a real scrollbar on
its right edge — the thumb sized and
placed from the scroll extents, draggable, with track clicks jumping
straight there — because a five-thousand-photo grid without one gives
no sense of where you are.

Selection is plural: click selects one, ⌘-click toggles, Shift-click
(and Shift+arrows) span a range, and the tray counts the take. A drag
carries the selection — as the picked-up photo's own thumbnail square
riding the pointer, with a count badge when it carries several — to a
sidebar **folder**, which moves the files (each photo's `.schist`
sidecar and versions travel with it), or to a **bucket**. Buckets are
Picasa's tray with names: persisted baskets photos are dragged into,
viewed by clicking their sidebar row, and acted on as a group from
their right-click menu — **Select all**, **Save all as ZIP…**,
**Process all…** (the batch dialog below) and **Move all to
folder…**.

A drag that leaves for another window leaves Schist altogether: the
moment the pointer is over someone else's window, the internal drag is
handed to the platform's own drag-and-drop — a pasteboard session on
macOS, OLE on Windows, XDND on X11, a data source on Wayland — so
dropping on Finder, Explorer
or a Linux file manager **copies** the photos there. Copy, always and
only: the gallery watches folders in place, and a drag that quietly
moved the originals out of a library would be a poor surprise. The
trigger is "over a foreign window" rather than "outside our
rectangle", since a file-manager window sitting on top of the gallery
is both — except on Wayland, where no client may ask whose window is
under the pointer; there the trigger is the pointer leaving our own
rectangle, which the held button keeps reporting past the edges, and
a file-manager window laid *over* the gallery is the one case it
cannot see. Wayland is also the one platform where the toolkit has to
start the drag itself (only the client that saw the button press
holds the serial a compositor demands), so that lives in our gpui
fork: a `wl_data_source` offering `text/uri-list`, copy only, and the
compositor delivers it wherever the pointer lands.

An archive holds what the gallery shows: an edited photo goes in as
its edit, never the untouched original, and each entry keeps the
photo's own format when that format is lossy — a JPEG stays a JPEG,
byte-for-byte when it is unedited (re-encoding would only cost a
generation) and at quality 92 when it is not. Everything else becomes
a PNG, as does anything lossy nothing here can write back: an edited
HEIC lands as a PNG. A camera raw is the other way round — the capture
is worth more than any rendering of it, and nothing writes one — so an
unedited raw goes in byte-for-byte under its own extension, and only an
edited one becomes a PNG. The writer is hand-rolled: it deflates each
entry and keeps the smaller of deflated and stored (a JPEG or PNG is
already compressed and usually stays as it is), and it streams one
photo at a time, so a whole bucket never has to fit in memory.

"+ New bucket" asks for a name (an empty one falls back to "Bucket N")
and the bucket is born holding the current selection. Photos have
their own right-click menu too: Edit (several selected open as tabs,
capped at a hundred), Reveal in file manager, Add to bucket, Process…,
Move to folder…, and Revert to original for edited photos (the edit
sidecar goes into `versions/` rather than being lost) — acting on the
whole selection when the click lands in it — and one of two ways out: several selected photos offer **Save
N as ZIP…**, a single one offers **Save image as…**, a dialog with the
format (every codec that exports), quality where the format takes
one, and a scale slider from 10% to 100% that says what it comes to
in pixels. It saves the photo's edit when it has one, flattened, and
never touches the original.

**Process…** is the batch dialog, for a selection or a whole bucket:
one recipe run over every photo. It has a turn (rotate by a quarter or
half turn, flip either way), a size (the two built-in waifu2x ×2
upscalers, no download needed), and a colour section where any number
of adjustments stack up — Brightness/Contrast, Levels, Exposure,
Vibrance, Hue/Saturation, Color Balance, Black & White, Photo Filter,
Channel Mixer, Invert, Posterize, Threshold — each with the same
sliders its adjustment layer has in the editor. The recipe applies in
that order: turn, enlarge, then the adjustments go on top as
adjustment layers. Where it lands is the last choice. **Gallery
edits** writes each photo's `.schist` sidecar exactly as ⌘S would —
the adjustments stay live layers you can retune in the editor, an
existing edit is what the recipe applies to, and the previous sidecar
is kept under `versions/` — so the originals are never touched and
the grid shows the results. **Copies beside the originals** flattens
each result to `<name>-edit.<ext>` in the photo's folder (never
overwriting: a second run gets `-2`), and **Copies in a folder…** asks
where; both take a format and, where it applies, a quality. Photos are
processed one at a time on the background executor with the tray
counting, since an upscale is seconds per megapixel.

## Video

Local MP4, MOV/M4V, MKV, WebM, AVI, MPEG, MTS/M2TS and 3GP files appear
alongside images with a video badge and a poster frame. Open them from the
gallery, File ▸ Open, a drop, or the command line to show the video viewer.
Videos do not become image documents or receive image-edit sidecars.

The viewer offers silent playback, a seek bar, previous/next frame buttons,
and a timestamp. Space toggles playback; the arrow keys step through frames.
**Edit frame** (Enter) opens the selected source frame at full resolution as
a new unsaved image. Saving it asks for an image destination; the video is
never overwritten. Escape or **Back to gallery** closes the preview.

**Find sharper frame** examines the frames within half a second on either
side of the selected moment, comparing luminance edge sharpness at a common
size. It selects the best nearby candidate for inspection before editing;
it cannot remove motion blur or guarantee that the clip has a sharp frame.
Frame selection uses decoder timestamps, including variable-rate footage.
Phone rotation and pixel aspect ratio are applied to previews and captures.
Captures are 8-bit RGB images; this is not an HDR video grading workflow.

**Choose video editor…** picks an application (`.app` on macOS, an executable
on Windows or Linux) and opens the original video in it. Schist remembers
that choice in `library.json`; **Open in video editor** uses it next time.
You can change the choice in the viewer at any time.

On iOS and Android, **Open in another app…** presents the system share sheet
or app chooser. Compatible installed editors can import the original video;
the source is never opened for writing by Schist. Android grants read access
to just the selected file through a private content provider.

On iOS, **Import…** accepts both photos and videos from Photos. Movies can also
be opened from Files or another app. On Android, **Import…** opens the system
media document picker, copies the selected items into Documents/Imports, and
adds that folder to the gallery. Videos sent through Android's Share or Open
With actions follow the same import path before opening. These explicit
selections do not require broad camera-roll video permission.

The mobile viewer has touch-sized controls, a wrapping timeline, and a
scrollable layout for small screens. Playback pauses when the app loses focus.

Preview and frame extraction use **AVFoundation on macOS and iOS/iPadOS**, **Media Foundation
on Windows**, **MediaExtractor/MediaCodec on Android**, and the system
**GStreamer 1.x on Linux**. No FFmpeg executable,
ffprobe, or bundled FFmpeg library is required. Linux loads GStreamer at runtime
and needs its playback, videoconvert, videoflip, appsink, demuxer and decoder
plugins (for example, OpenH264 or hardware H.264 decoding). The optional
FFmpeg-backed `gst-libav` plugin is excluded from decoder selection.

Codec support depends on the platform's available decoders; recognizing a
container extension does not guarantee every codec inside it can play. If a
file cannot be decoded, the viewer displays the error and still offers the
external editor. Playback is silent; use that editor for audio and video work.
Video works with local files on desktop and mobile. The browser and Cloud
do not accept video yet.

`make check-video` exercises native decoding with small original H.264 fixtures,
including variable timestamps, phone rotation, capture after seeking, and a
nearby sharper frame. Linux requires the GStreamer plugins above to run those
decoder tests. The fixtures can be regenerated on macOS with
`make video-fixtures`, which uses AVFoundation's encoder.
`make check-video-ios-native` runs the frame tests in a booted iOS Simulator;
`make check-video-android-native` exercises real MediaCodec decoding on a
connected Android emulator or device. Neither test needs FFmpeg.

Videos are excluded from image batch processing and retain their original
bytes and extension when included in a gallery ZIP. Their thumbnails describe
only the poster frame; image search and People do not index the entire clip.

## The AI panel

The editor's AI panel (View ▸ AI Panel, ⌘⇧A) is the gallery's too, on
its own switch — a chat column beside a grid of photos is different
furniture from one beside a canvas, so each room remembers whether it
is up — while everything else is shared: the harness, the model, and
the conversation itself. What changes is the prompt. A conversation
started in the gallery runs under a prompt that describes the gallery
and its tools; step into the editor and send again, and it is resumed
under the editor's, so the transcript and the agent's memory carry
over and the agent learns where it now is.

The in-app MCP server publishes the gallery beside the document tools,
as `gallery_*`: `gallery_state` (folders, counts, grouping and groups,
selection, buckets and their rules, the current search, the map
filter, the index's progress), `gallery_list` (the grid, one group by
title, or one bucket by name, paged), `gallery_search` (the search
box's own ranking, answered in the reply and shown in the box),
`gallery_thumbnail` (the cached thumbnail as an image, so the agent
can look), `gallery_select`, `gallery_bucket_create` (optionally with
a smart query), `gallery_bucket_add`, `gallery_group_by`,
`gallery_content_filter` (read or switch the content filter, with
counts of flagged, clean and not-yet-scored photos; switching it on
needs the model), `gallery_flagged` (photos by verdict, paged),
`gallery_people` (the People album, or one person's photos by name —
which also shows them in the grid), and `gallery_open`, which takes a
photo into the editor where the document tools then apply.

The headless server has the gallery too. `schist-mcp`, the stdio
server other agents drive, publishes the same `gallery_*` family over
the gallery's files on disk — `library.json`, the scan of its folders,
the index snapshot, the thumbnail and score caches — through the
`schist-gallery` crate that now owns those formats for both. It reads
what the app wrote, so it sees whatever the app has indexed and no
more; `gallery_search` ranks the snapshot's embeddings, `gallery_open`
opens the photo (its edit sidecar when there is one) as a new editing
session, and the bucket tools write to the library file, which the app
reads at launch. Selection and grouping belong to a window and are the
one thing it cannot see. Every tool does what a click would, in front of the
user; photos are named by path throughout.

A bucket can also fill itself. The New/Edit Bucket dialog (right-click
▸ Edit bucket…) takes an optional **rule**: a search query ("dog on a
beach" — same engine and same 0.15 floor as the search box, place
names understood the same fuzzy way), a **Hide** query whose matches
are subtracted ("dog on a beach, but not screenshots"), an **area** drawn on the same
navigable map the import filter uses, or any combination of these. Every
inclusive condition must hold and no Hide condition may match. A smart bucket
(marked ✦ in the sidebar) re-scores whenever the
index moves, so it keeps itself current as photos are imported, edited
and indexed; its header says what the rule is, and its contents are
the hand-added photos in drop order followed by the matches, best
first. Hand-adds still work on top of a rule; removing a matched photo
doesn't (the rule would just put it back), which is why the menu only
offers it for hand-added ones, and why "Clear" on a smart bucket is
"Clear added photos". A query rule waits politely when the Search
models aren't installed — it matches nothing rather than everything —
while an area rule works standalone from EXIF alone. Rules persist;
the matches are recomputed each session.

Negative smart-bucket matching was inspired by
[Rachel (@chaotictransfem)](https://x.com/chaotictransfem/status/2102145408944263393)'s
one-off positive/negative image classifier idea. If the Search models are not
installed and neither metadata nor a place can answer a negative query, the
smart portion stays empty rather than admitting photos it was meant to hide.

The grid drives from the keyboard too: arrow keys move the selection —
left/right by one photo, up/down by a visual row, worked out from the
grid's real width — Enter opens it in the editor, and the grid scrolls
to keep the selection on screen. Escape still belongs to the search.

Folders are watched in place, never copied. Scanning is recursive
(skipping dot-directories), capped at 5000 files, and re-runs every time
the gallery opens. Thumbnails render lazily — a cell coming on screen is
what queues its decode — through `schist-preview`, so a layered PSD costs
its embedded composite rather than a full recomposite, and finished
thumbnails are cached as PNGs under the state directory keyed by path,
mtime and size, so the second launch is instant. HEIC thumbnails need
the same libheif the editor uses; when they start failing for want of
it, the gallery raises the managed-download offer once, and retries the
failed thumbnails after it installs. Camera raw thumbnails come from
the JPEG the camera embedded, turned upright, rather than from
developing the sensor data, which takes a second or more a file.

The grid is virtualised: rows of cells only really exist within a
viewport's height of the screen, and everything further collapses to
measured spacers — a five-thousand-photo library lays out a screenful
of real cells per frame, not five thousand. Index-only loader batches
also repaint on a throttle rather than per batch, so background
indexing cannot saturate the UI with rebuilds.

Memory stays bounded. Decoded thumbnails live under a ~256 MB budget —
past it, the least recently shown are dropped back to the disk cache
they reload from — and the gallery's neural models (the content scorer
and the two search towers, several hundred resident megabytes between
them) load only when their feature is exercised: the towers wait for
the search box to be focused rather than loading on open. When the
gallery leaves the screen for the editor, the models are released and
the thumbnail set parks at a fraction of its budget. Scores, positions
and embeddings persist in caches beside the thumbnails, so a fully
indexed library never reloads the models at all — not for reopening,
not for smart buckets, only for a photo or a query it has never seen.

## The Info tab

When the open file carries EXIF, the editor's side panel grows a tab
row above the colour panel — **Info** first and selected by default,
**Color** beside it — and Info shows what the camera wrote: make and
model, the lens, the exposure on one line (shutter, aperture, ISO,
focal length with its 35 mm equivalent), bias, flash and white balance
and metering, when it was taken, the pixel size in megapixels, the
software, and, when the photo has a position, where — the nearest
gazetteer city with the coordinates and altitude, and the same
navigable map the gallery uses opened on the spot at street scale
with a red-and-white blip on it. The rows are their own scrolling
region — bounded at about three, with a thin thumb beside them when
there is more — and the map sits fixed beneath at 16:9 across the
panel. For a gallery edit the EXIF is read from the original photo
(the sidecar is a PSD and has none). A file
with no EXIF gets the colour panel alone, exactly as before. The tab
choice lasts until the document changes.

## The content filter

Preferences ▸ Gallery ▸ "Hide photos the content filter flags as
explicit" (off by default) keeps flagged photos out of the grid, with
the tray saying how many are hidden. The judgement comes from the
**Content (NSFW Filter)** model — the NSFWJS MobileNet (Infinite Red /
GantMan, MIT), 17 MB, fetched like any other model under Filter ▸
Neural Filters ▸ Manage Models and verified against a pinned hash.
Each photo is scored once, on its thumbnail as it loads, and the scores
are cached beside the thumbnail. A photo is flagged when porn+hentai
reach 0.5, or "sexy" alone is nearly certain (0.9) — that class fires
on bare shoulders and swimwear, so summing it in flagged most of a real
camera roll. Without the model nothing is flagged — the preference says
so, and its switch stays disabled until the model is installed.

The filter holds at the door too: while it is on, flagged photos never
leave in a ZIP — not from a selection, not from a bucket's "Save all",
not when an agent asks — and the status line says how many stayed
behind. The menu rows count only what would actually go.

## Cameras

Import… looks for mounted volumes with a `DCIM` directory — at the root
or one storage-folder down, the way MTP phones nest it. The roots
scanned are `/Volumes`, `/media`, `/run/media/$USER`, `/mnt`, and the
GVFS mount directory (`$XDG_RUNTIME_DIR/gvfs`), which is how an
unlocked iPhone (`afc:`), a PTP camera (`gphoto2:`) or an Android phone
(`mtp:`) appears as files on a Linux desktop.

On macOS an iPhone never mounts as a filesystem, so the gallery asks
**ImageCaptureCore** — the framework behind Image Capture and Photos —
what is plugged in (`crates/editor/src/workspace/library_icc.rs`; the
delegate class is assembled at runtime, like the Quick Look providers).
Connected iPhones and PTP cameras appear beside the mounted volumes in
the picker; downloading runs through `requestDownloadFile` with
progress in the tray, the phone must be unlocked with Trust answered
(a locked phone is reported, not hung on), and the place filter is
applied to each file as it lands — a declined photo is downloaded,
inspected and removed, since a device gives no way to read EXIF without
downloading.

Picking a source opens the import options:

* **The map.** A navigable OpenStreetMap view, driven like any web map:
  drag to pan, scroll to zoom about the pointer, ± buttons for steps.
  Shift-drag (or the Draw area button) draws a rectangle on it — the
  boundary — and preset chips ("New York City", "Tokyo", …) jump there
  and set their box, which can then be panned away from or redrawn.
  Tiles are standard rasters from tile.openstreetmap.org, fetched on
  demand with an identifying User-Agent per the tile policy, cached
  under the state directory, attributed in the dialog.
* **The filter.** With a boundary set, only photos whose EXIF GPS
  position falls inside it import; photos without a recorded position
  stay on the camera. No boundary imports everything. The boundary
  survives closing the dialog, so a re-run imports the same place.
* **Destination.** `~/Pictures/Schist Imports/<boundary name>` when
  filtered (the preset's name, or "Selected Area" for a drawn box),
  `…/<volume>` otherwise. Already-imported files (same name and size)
  are skipped, so re-running an interrupted import is safe.

The destination folder joins the watched list automatically.

When a Schist Cloud folder or bucket is selected, **Import…** opens the same
source picker and options, with that cloud destination shown in the dialog.
The imported files are staged temporarily and uploaded there; the staging folder
does not join the local gallery. See [cloud.md](cloud.md#gallery-and-documents).

## Editing and versions

Double-click a photo or choose **Edit** in the tray to open
[Photo Development](workspaces.md#photo-development). The filmstrip follows
the current gallery view. For a geotagged image, the map at the bottom of
the sidebar expands to the location of the shot.

Right-click a photo and choose **Open in Editor** to go directly to the full
editor. Both routes reuse an open edit, including unsaved changes. Saving a
local gallery photo writes a hidden sidecar beside the original file.

```
photos/trip/sunset.jpg
photos/trip/.schist/sunset.jpg.psd          the layered edit, ⌘S writes here
photos/trip/.schist/versions/<t>-sunset.jpg.psd   one per save before it
```

Every save first copies the previous sidecar into `versions/` stamped
with the time, so the edit history is a row of ordinary PSD files —
version control that needs no client. Re-opening the photo from the
gallery opens the sidecar, layers intact; the gallery thumbnail renders
from the sidecar too, so the grid shows the edit (badged "edited"), while
the original stays byte-identical for everything else that reads it.

Deleting a photo's `.schist` entry — or the whole directory — reverts it
to the original everywhere; Schist treats an absent sidecar as "never
edited".

**Version history…** in a photo's right-click menu, the photo viewer,
or the editor's History panel for a gallery photo opens the visual
history. The current saved edit comes first, followed
by earlier saves from newest to oldest and the untouched original.
Six thumbnail cards load at a time; **Newer versions** and **Older
versions** browse the remaining pages. Saves with the same timestamp
have a sequence number, so saving twice within a second keeps both
versions. Existing timestamp-only versions continue to work.
If a previous edit cannot be archived, saving, reverting, or batch
replacement stops for that photo and keeps its current edit intact.

Click a thumbnail and drag the white divider over the comparison:
the original is on the left and the selected version on the right.
Both fit the same preview area with their aspect ratios preserved,
including edits that changed the canvas size. The comparison uses
previews up to 1200 pixels across; it is not a full-resolution pixel
inspection view. Dates are displayed in UTC. Unreadable previews report
their failure and leave the full document available to try opening.

**Restore as copy** opens the selected original, current edit, or older
PSD in a new unsaved editor tab, preserving its layers. Its first Save
asks for a destination. Restoring does not replace the photo, its
current edit, or any saved version. Cancelling the history while a copy
loads discards that pending open. Unsaved editor changes are not part
of the saved history; save them first to make them appear here.

The `versions.lang` catalog includes translations for every shipped locale.
Catalog validation checks keys, placeholders, locale aliases, and font coverage.

## Search

On desktop, type in **Search photos** to find a filename, variant name,
caption, keyword, person or place. You can combine words from the filename
and caption. Filename search works as soon as the folder scan finishes,
even while Schist is still reading photo metadata.

For visual search, click the sparkles beside the field. On a phone, choose
**⋯** → **Enable Photo Search…**. The dialog lists both
models, their sizes and licences. If you agree, the toolbar shows the
download progress. Both models run locally and photos stay on your device.

The box in the gallery's top strip searches photos by what is *in*
them: type "dog on a beach" and the grid becomes one strip ranked by
similarity. It works on embeddings — every photo mapped into the same
512 dimensions as the words, by the two **Search** models in Manage
Models (MobileCLIP-S0's towers, ~46 MB for images and ~170 MB for text,
revision-pinned and hash-verified; the pair was chosen empirically —
its convolutional image tower runs in ~200 ms under tract where a same-
size ViT took eight seconds).

Photos are embedded in the background as their thumbnails process, and
when nothing on screen wants a thumbnail the loader spends its idle
time indexing the rest of the library; the box shows the index's
progress. The finished index persists as one snapshot file in the
state directory, written whenever the loader catches up and restored
in one read at the next launch — so a library is indexed once, not
once per session, and only new or edited photos (matched by mtime)
ever go through the loader again. Vectors are cached beside the thumbnails (`.embed`) and held
in memory — ranking is a dot product over the lot, which at gallery
scale needs no database fancier than a loop. The text side runs a
CLIP byte-level BPE tokenizer implemented in `schist-neural` and pinned
against the reference tokenizer's output, then the text tower, in
milliseconds per query; results update per keystroke, Escape clears,
and results below a 0.15 cosine are dropped rather than padded with
shrugs.

A query that names somewhere also searches *where* photos were taken:
each photo's EXIF position is probed and cached during indexing, and
every one- to three-word window of the query is matched against an
embedded gazetteer (GeoNames cities of 100k+ people plus aliases,
CC-BY 4.0) — exactly, by prefix ("san fran"), or within a typo or two
("new yrok"). A resolved place boosts photos by distance to it, fading
out by three city-radii, and the results header says which place was
understood ("Search results · near New York City"). Location search
works even without the embedding models; with them, "dog in new york"
blends both readings.

A search made while viewing a bucket stays inside it: the bucket
filters first — its hand-added photos and, for a smart bucket, its
rule's current matches — and the query ranks what is left, under a
"Bucket · <name> · Search results" header. The scoping happens before
the two-hundred cut, so a bucket's matches are never crowded out by
the rest of the library, and the search follows the bucket: click
another bucket (or none) under a live query and it re-ranks there,
a smart bucket refilling re-ranks too, and Escape clears the query to
show the whole bucket again. Both `gallery_search` tools take an
optional `bucket` — the in-app one views the bucket as it searches,
so the user sees what the agent saw; the headless one sees only the
hand-added photos, as its `gallery_list` does.

## People

The People album, the way Picasa did it. Two models under Manage
Models do the work, both downloaded once and run locally: **Faces
(Detection)** — UltraFace, the same 1.2 MB detector Skin Smoothing
uses — finds the faces in each photo as its thumbnail goes through the
loader, and **Faces (Recognition)** — SFace from the OpenCV Zoo,
38.7 MB, Apache-2.0 — turns each one into 128 numbers whose cosine says
whether two faces are the same person. Detection runs on the thumbnail
(the detector's own frame is 320×240, so a thumbnail is already more
than it looks at); the recogniser crops big faces from the thumbnail
and small ones — a group photo's — from a 1024 px decode: the one kept
from rendering the thumbnail when the models were already installed,
otherwise one more decode of the original, once. A face the recogniser
cannot embed is recorded as tried, so no photo is asked again on every
pass; a recogniser file that is installed but will not load switches
recognition off for the session rather than leaving every face owed. Until the
models are installed the sidebar's PEOPLE section offers "+ Find
faces…", which opens one licence dialog for both.

Boxes are stored as fractions of the photo, not pixels, so a tag is the
same box in the thumbnail, the viewer and the original. Detections are
cached beside the thumbnail (`.faces`, with the vectors) and ride in
the index snapshot; the names are the user's and live in
`library.json`.

Naming happens in the **viewer**: Space on a selected photo, the tray's
**View** button, or "View & name people" in the right-click menu shows
the photo big with every face boxed, and a PEOPLE IN THIS PHOTO panel
beside it with a crop per face. Click a face (in either place), type a
name, Enter. Names already known complete as you type; a face the
detector missed is added by dragging a box round it on the photo; a
detection that is not a face — or not anyone worth naming — is waved
away with "Not a face". Naming a face teaches the recogniser: every
unnamed face in the library that lands above a 0.5 cosine of the
person's mean vector is put with them at once, as an *automatic* tag
(the tray says how many followed), and photos indexed later get the
same treatment as their faces arrive. Between 0.45 and 0.5 a face is
only offered — "Is this Ann?" with a Yes button — rather than taken
(SFace's authors use 0.363 on aligned crops; ours are plain squares
round the detector's box, which spreads the scores, so the bars sit
above where different people landed in testing). Automatic tags are
marked "auto" in the panel and on their box, with a "Not them" button;
saying no remembers that this face is not that person, so the
recogniser does not put it back — and only hand-named faces feed a
person's mean vector, so one wrong guess cannot steer the next. A
face drawn by hand gets its vector from the viewer's decode on the
spot, so it counts too. Arrows
walk to the next photo, Escape leaves the name field, then the viewer;
Enter with nothing focused opens the photo in the editor, as it does in
the grid. Double-click on a thumbnail still goes straight to the
editor.

The sidebar lists each person with an avatar, their name and photo
count; clicking one shows their photos under a "People · Ann" header.
The counts are right from the first frame: last launch's numbers are
kept in the state directory (`people.json`) and shown until the index
snapshot has been read back, and the idle indexer waits for that
snapshot rather than re-reading per-photo caches it is about to be
handed — so the unnamed tally no longer creeps up on load.
With a bucket (or folder) on show the People rows work inside it: the
counts are the person's photos in that bucket, the grid shows only
those, and the header says so ("People · Ann · in Trip"). Clicking the
person again lifts the person filter and the bucket is back as it was;
right-click offers Rename… (renaming to a name somebody else already
has merges the two) and Forget person (the faces go back to unnamed;
nothing is deleted). An "Unnamed faces" row gathers every photo with a
detected face nobody has named or dismissed — Picasa's Unnamed album,
where the naming gets done. A person's name in the search box pulls
their photos in ahead of anything the towers rank ("ann at the beach"
finds Ann's beach photos first), and the results header says "· with
Ann"; a name alone needs no search models at all. The `gallery_people`
tool lists the album for the AI panel and the headless server, or one
person's photos by name.

## What is persisted

`~/.config/schist/library.json`: the watched folders, the recent-files
list the start screen shows, the thumbnail size, the buckets (smart
albums' rules included), the slideshow's options, and the
people — every named face (hand-made or automatic), every detected
face waved away, and every "not them". Thumbnail caches
live under the state directory (`~/.local/state/schist/thumbs`) and can
be deleted freely.

## Similar photos and capture bursts

Choose **Similar photos** in the local gallery sidebar to scan the current
view. Folder, bucket, person, search, map and content filters determine this
snapshot; videos are excluded. **Refresh** takes a new snapshot after changing
filters or files. The scan runs in the background, reports the actual number
of inspected sources, and supports **Cancel**. Cancellation takes effect after
the current image decoder returns; partial groups are discarded and completed
image signatures remain cached for the next scan.

**Visual matches** groups likely duplicate originals, including resized copies
and lightly recompressed versions. Thresholds of **2/64**, **6/64** (default)
and **10/64** permit progressively more difference in a 64-bit difference hash.
An additional comparison of 8×8 RGB samples and aspect ratios rejects common
hash collisions, such as unrelated solid-colour images. Every member matches
the first photo in its group: a chain of weak pairwise similarities cannot
join dissimilar endpoints. The displayed distance is relative to that first
photo. These are suggestions for human review, not proof that two files are
identical. Crops, rotations, substantial edits, different exposures and some
low-detail scenes can be missed or incorrectly suggested.

**Capture bursts** groups photos in the same directory with capture times at
most two seconds apart, limiting each group to a ten-second span. The distance
readout shows seconds from the first photo. EXIF DateTimeOriginal (or DateTime)
provides capture times; the filesystem modification clock is never substituted.
Photos without a valid capture time are excluded. Cameras lacking subsecond or
time-zone data can produce ambiguous groups, and photos from different cameras
in the same directory may be suggested together. Burst groups do not require
visual similarity.

The review panel shows the first original and one candidate side by side,
using previews up to 1600 pixels on their longest edge. The **Photo** Back/Next
buttons (or left/right arrows) move through candidates; the **Group** buttons
move between groups. On narrow windows the panes wrap. **Edit** opens the
candidate through the usual gallery editor, including any existing Schist
edit. Pair previews and visual matching always use the originals.

**Keep**, **Reject**, and **Reset** save reversible review marks. The current
mark is shown above each preview. Rejecting the last undecided or kept photo in
a group is disabled; a changed or missing source must be rescanned before a
new decision can be saved. These review marks do not delete or move files,
change image metadata, or silently select a winner. They belong to this review
workflow and are stored separately from gallery selection, under
`similar-review.json` beside `library.json`. Marks are bound to the original's
size and nanosecond modification time, so replacing a file does not inherit an
old decision. Write failures are shown in the panel and do not update the mark.

Image signatures are cached under `schist/similar-v1.json` in the gallery state
directory. Unchanged originals reuse their signature; changed originals and
failed decodes are retried. Capture metadata is refreshed even when pixels are
cached, allowing sidecar metadata changes to affect later scans. Missing
originals are pruned from this disposable cache, which is capped at 10,000
signatures and 32 MiB of JSON. A BK tree indexes candidate hashes instead of
comparing every image pair. No model download or network service is required.
Unreadable images count as failures; capture bursts may still include their
metadata, in which case the review displays “no preview”.

Validation: `make test-gpx-duplicates` covers the duplicate finder and GPX
geotagging below. `make test-similar-photos`, `make check-similar-photos`, and
`make check-i18n` cover image similarity, anchored groups, burst boundaries,
cache invalidation, cancellation, decision safety, editor compilation and all
shipped translations/font coverage.

## Finding duplicates

**Gallery ▸ Find Duplicates…** opens the same review panel over every watched
folder, ignoring the current folder, bucket, search, map and culling filters.
Virtual copies are not scanned (they are not files of their own). The scan runs
in the background with progress and **Cancel**, like Similar photos.

**Identical files** are found by size first; only files that share a size with
another are read, through a streamed SHA-256 (1 MiB reads, so file size does
not decide memory use). A file rewritten while it is being read is skipped.
Each hash is stored in the gallery's index snapshot (`index.v1`) with the file's
length and nanosecond modification time, so a rescan only reads new or changed
files. Videos take part in this pass; empty files do not.

**Near duplicates** reuse the Similar photos signatures and cache (difference
hash plus an 8×8 colour check): resized, re-encoded and very slightly cropped
copies of one picture. The threshold buttons apply. Identical copies take part
through one representative, so a pair of identical files is not also listed as
a visual match. Near-duplicate matching covers the first 10,000 stills of a
scan (the signature cache's limit) and says so when a library is larger;
identical-file detection has no such limit. Crops beyond a few percent, rotations
and different exposures are not matched.

Each group starts with a **Suggested keep**, chosen in this order: a camera raw
over any rendered copy; then the most pixels; then the format most likely to be
the capture (JPEG/HEIC before TIFF/PNG before WebP/GIF/BMP); then the member
with a Schist edit or an XMP sidecar; then the earliest capture (or file) time;
then the larger file. **Keep This One** on the right-hand photo overrides it.
Raw dimensions are not read, which is why raws are ranked first rather than by
size.

Group actions:

- **Compare** opens the synchronized two-photo comparison of the keeper and the
  candidate; closing it returns to the review.
- **Keep All** records every member as kept (in `similar-review.json`, bound
  to each file's size and modification time) and removes the group; it stays
  hidden on later scans until one of its files changes.
- **Reject Others** sets the culling Reject flag on every member but the
  keeper, as the X key does. Nothing moves.
- **Move N Others to Trash** asks for a second click, then moves every member
  but the keeper to the platform trash (the freedesktop trash on Linux, the
  Trash via NSFileManager on macOS, the Recycle Bin on Windows). Schist never
  deletes outright: where there is no trash, nothing happens and the failure is
  reported. Immediately before each move it checks that the keeper and the
  duplicate are different files and both unchanged since the scan, and for
  identical groups re-hashes both. A duplicate with a Schist edit, virtual
  copies or an XMP sidecar is refused (flag it instead), so no edit or metadata
  is orphaned. Restoring from the trash brings a file back unchanged.

## Geotagging from GPX tracks

Select photos and choose **Geotag from GPX Track…** (right-click, or the
Gallery menu), then pick one or more GPX files. GPX 1.0 and 1.1 are read; timed
track points (`trk/trkseg/trkpt`) are used, with timed route points and then
timed waypoints as fallbacks for files without them. Elevation (`ele`) is kept.
Points with invalid coordinates or unreadable times are skipped; a file that is
not well-formed GPX fails the whole load rather than giving a silently partial
preview. **Add GPX Files…** merges more tracks, such as one per day.

Each photo's capture time is matched in UTC:

- An XMP capture time wins (including an explicitly cleared one, which means
  "no time"); otherwise EXIF DateTimeOriginal (or DateTime) with
  SubSecTimeOriginal. When the camera recorded OffsetTimeOriginal (or an XMP
  time carries an offset), the time is absolute.
- Times without an offset are camera-local. **Photo time zone** says which UTC
  offset they were in; it defaults to this computer's offset on the photos'
  date, summer time included. It never changes times that carry an offset.
- **Camera clock correction**, in seconds or `±h:mm:ss`, is added to every
  capture time — for a camera clock that ran slow or fast.

A position is linearly interpolated between the two logged points around the
capture time, the short way across the antimeridian, along with elevation when
both points have one. Segments are never joined: across a `trkseg` boundary, or
between two points further apart than **Maximum gap**, a photo is not tagged. A
photo up to the maximum gap before or after a segment takes that segment's end
point. Photos that already have a location are skipped unless **Skip photos
that already have a location** is cleared. Photos without a capture time are
never guessed from the file clock.

The dialog's map draws the tracks and a dot where each photo would land, with
counts of photos that will be tagged and of each reason for skipping; changing
a field updates them. **Write Locations** writes `exif:GPSLatitude`,
`exif:GPSLongitude` and, when the track has elevation, `exif:GPSAltitude` /
`GPSAltitudeRef` through the same XMP sidecar path as [Photo
metadata](photo-metadata.md): originals are untouched, each previous packet is
kept under `.schist/metadata/`, and a partial failure lists the failed photos.
Undo is the same as for any metadata edit: restore the kept packet, or clear
GPS in Photo metadata.

## Photo culling and comparison

The local gallery has a **Selection** row for decisions on the selected photos:
click a star count (0 clears it), **Pick**, **Reject**, or a colour dot. Colour
names and shortcut keys appear on hover. Decisions are independent: changing a
rating keeps the flag and colour. Reject is a flag; it never deletes a file.
Thumbnails show the rating, flag and colour together.

The keyboard applies the same decisions to the selection, or to the active photo
in the viewer/comparison. Search fields and dialogs retain their normal keys.

| Key | Decision |
| --- | --- |
| 0–5 | Clear rating or assign one to five stars |
| P / X / U | Pick / reject / clear flag |
| 6 / 7 / 8 / 9 / M | Red / yellow / green / blue / magenta |
| L | Clear colour label |
| C | Compare the two selected still photos |

The **Filter** row combines a minimum rating, an optional flag and an optional
colour. Clicking an active filter removes it; **All** resets them. It applies to
folder/date/place groups, search results, the map and navigation. Filter changes
remove hidden photos from the grid selection. Filters reset at launch; decisions
persist across relaunches and rescans in the `culling` field of `library.json`.
Originals and image metadata are untouched. Schist moves decisions when moving a
photo between folders; failed or rolled-back transfers keep decisions with the
original. Moving or renaming photos outside Schist does not relocate their records.

Select exactly two still photos and choose **Compare two photos** (C). The active
pane has an accent border; click either image or its filename, or press Left,
Right or Tab, to choose the photo that receives decisions. Scroll or use +/− to
zoom both panes together; drag either pane to pan both around the same normalized
point. **Fit on Screen** (F) resets the shared camera. **100%** displays one active-image pixel per logical screen pixel
(within the zoom limits). Enter edits the active
photo; Escape, Space or **Close** returns to the gallery.

Comparison decodes supported raster images at their original resolution up to
32 megapixels and 8192 pixels per edge, with a 128 MiB decoder allocation limit
and EXIF orientation.
Layered files, camera raws, HEIC and larger rasters use Schist's preview pipeline
(up to 2048 pixels on the longest edge), explicitly marked **Preview** in the
pane. Existing edits are shown from their PSD sidecar. Zoom magnification is
relative to each pane's fitted image, from 1× to 32×; the panes share normalized
position, so differently sized photos stay comparable. Decode failures are
shown in the affected pane. The two decodes run off the UI thread, sequentially
to bound temporary memory, and closing comparison releases its image handles.

**View ▸ Clipping Warnings** (⌥J) and **View ▸ Focus Peaking** (⌥⇧J) draw over
the photo in the viewer, both comparison panes and the Similar photos review,
as they do on the editor canvas. Each overlay is computed from the decoded
preview at about the displayed size and cached per image. See
[viewer overlays](viewer-overlays.md).

## Smart albums

A smart album is a saved search that stays live: a bucket whose contents
come from rules over metadata the gallery has already indexed. They have
their own **SMART ALBUMS** section in the sidebar, above the buckets, and
**+ New smart album…** (or Gallery ▸ New Smart Album…) opens the editor:
a name, whether to match **all**, **any** or **none** of the rules, and the
rules themselves —

| Rule | Reads |
| --- | --- |
| Rating | the culling stars: at least, at most or exactly 0–5 |
| Flag, Colour label | Pick / Reject / none, and the five colours or none |
| Keyword | the XMP sidecar's keywords (part of a keyword matches) |
| Date taken | `YYYY-MM-DD` from/to, either end open; `2024` or `2024-07` work as whole years or months |
| Camera, Lens | make and model, and lens model, from the EXIF |
| File type | JPEG, PNG, HEIF, AVIF, JPEG XL, WebP, TIFF, camera raw, layered documents, video, other |
| Has location, Place | an EXIF/XMP position, and the gazetteer city the photo groups under |
| Person | a name from People |
| Folder | a watched folder or any folder inside one |
| Edited, Has earlier versions | a `.schist` edit sidecar, and kept saves under `versions/` |

**Add group** nests one more level, with its own all/any/none, so "five
stars and (picked or raw)" is two rows and a group. Text matches ignore
case and match part of a value; a rule left blank (no text, no folder
chosen) is ignored rather than emptying the album, and an album with no
usable rule holds nothing. An album holds at most 16 rules.

Albums are evaluated by the same background pass that keeps the query and
area buckets current, so they follow the library: a rescan, an import, an
XMP edit, a rating, flag or label (from the grid, the viewer or a slideshow),
a People name — each re-runs the pass, and the album gains or loses photos
without being opened. It never decodes a photo: every rule reads facts
already in memory, and only an album that asks about earlier versions lists
each folder's `.schist/versions` once per pass. Albums are buckets
underneath, so everything a bucket offers works — clicking one shows it,
right-click has **Edit smart album…** (name and rules), Select all, ZIP,
Process all, Move, **Play slideshow** and Delete, photos dragged onto one are
kept as hand-added extras, and a search made while one is on show stays
inside it.

Camera and lens come from the EXIF pass the gallery already makes, cached
beside the thumbnail as a two-line `.cam` file. A library indexed before
smart albums existed reads each photo's EXIF once more on the next
metadata refresh to fill that cache; until then, camera and lens rules
match nothing for those photos. Canon CR3 files carry no camera here, as
they have no capture time (see Cameras). Album rules persist in
`library.json` under the bucket's `filter` key; files written before smart
albums simply have none, and older builds ignore the key.

Smart albums are local only. Schist Cloud syncs brushes, actions and export
recipes through account libraries, but those are portable while an album's
rules name local folders and local People, and the provider has no album
kind; cloud buckets keep their own query rule. The AI panel's `gallery_state` lists each album's rules; the headless
`schist-mcp` server reports which buckets are albums but, as with smart
buckets, lists only their hand-added photos.

## Slideshow

**Slideshow** in the tray (or Gallery ▸ Slideshow…) plays what the grid is
showing — a folder, the date or place groups, a bucket or smart album, a
person, a search result, with the culling and map filters applied — from the
selected photo onwards; with several photos selected it plays just those.
A photo's right-click menu offers **Slideshow from here**, a bucket's
**Play slideshow**. A dialog asks first, and remembers the answers in
`library.json`:

* **Each photo** stays up 2–60 seconds.
* **Transition**: **Cut**, **Crossfade** (0.8 s, never more than a third of
  the slide), or **Ken Burns pan and zoom** — each photo starts fitted and
  glides 20% closer (or back out, alternating) towards the faces People
  found in it, weighted by size, or towards its centre when there are none.
  The camera never pulls a band of background into view along an axis the
  photo fills, and a portrait on a landscape screen pans only vertically.
* **Shuffle** (the chosen photo still opens the show) and **Loop** (a
  shuffled loop reshuffles each round, never opening on the photo it just
  ended with).
* **Videos**: skipped, or played silently through as their own slide.
* **Captions**: the photo's name, XMP caption, capture date, place and its
  stars, flag and colour.

The window goes fullscreen while the show runs (and comes back out at the
end if it was not fullscreen before), and the menu bar, sidebar and tray
step aside. Space pauses and resumes, ←/→ step, I toggles the caption, Esc
ends — leaving the grid selected on the last photo shown. The culling keys
work on the photo on screen and save exactly as they do in the grid (0–5
rate, P/X/U flag, 6–9/M/L label), so a show doubles as a culling pass; with
the caption off, a short note says what was set. Moving the pointer brings
up the controls (position, Previous, Pause/Play, Next, Info, End slideshow),
which fade after a few seconds; on touch screens they stay up. A show that
does not loop stops on its last photo, and Play starts it again.

Only the current slide, the next two and the previous one are decoded, at
the screen's own size in device pixels (640–4096 px on the long edge), never
at the original's resolution; slides leaving that window are released. A
slide's time starts when it is on screen, so a slow decode never shortens
it, and an unreadable photo says so for its time and the show moves on.
Edited photos show their edit, as the grid does.

The slideshow is part of the local gallery, so it runs wherever that does:
macOS, Windows and Linux, and in the same view on iOS and Android (where
fullscreen is the app's own and the touch controls stay visible; there is
no swipe gesture yet — use the buttons). The browser build has no local
gallery and the Schist Cloud gallery does not offer a slideshow: its photos
would have to be downloaded at full size to decode, which the cloud
viewers do not do today. Video slides use the same decoders as the video
viewer, so they need the same platform support (GStreamer on Linux); a clip
that cannot be decoded is skipped.

## Tethered capture

On Linux, macOS, Windows, iOS and Android, **Tethered capture** in the local gallery triggers a
compatible USB camera's shutter, downloads the new originals into a configured
session folder with collision-safe automatic names, adds them to the gallery,
and immediately shows the captured image for review. macOS uses ImageCaptureCore
and Linux links libgphoto2 in process; neither path launches a camera CLI or
deletes files from the camera. See
[tethered capture](tethered.md) for platform support (including browser WebUSB), setup, storage requirements, cancellation,
camera retention and platform limits.

## Named virtual copies

Right-click one local still photo and choose **Create virtual copy…**. Give it a
name such as “B&W”, “Warm”, or “Square crop”. A copy starts from the current
**saved** edit; save any open changes first. Without a saved edit it starts from
the capture. Copies appear beside their original in the folder grid, with their
names on the thumbnails. Double-click to edit; Save and batch **Gallery edits**
write only that copy, keeping its own previous saves in Version history. The
capture and the primary edit remain unchanged. RAW development data already
stored in a layered edit remains in the copied PSD.

Right-click a copy to **Rename virtual copy…** or **Delete virtual copy**. Names
can contain Unicode and punctuation and never change identity. Close its editor
tab before deleting. Delete hides the copy but retains its PSD, name record and
history on disk for recovery; it does not delete the capture or sibling edits.
Revert to original applies only to primary edits. A copy's Version history offers
the capture and its own saved edits; Restore still opens an unsaved document.

Export, ZIP and batch processing use each selected copy's pixels and layers.
Exports use the capture name and a filename-safe copy name; ZIP copies use PNG.
Batch copies beside originals land beside the capture, outside hidden storage.
Capture metadata (including XMP) belongs to the original and is shared across
copies. Ratings, selections and bucket membership use each copy's own identity.

Moving an original within Schist carries all its copies, deleted-copy records
and histories, with collision checks and rollback. Close open editors for that
capture first. A copy alone cannot be moved to another folder: move its original
or export a rendered image. Moving files outside Schist requires moving the
associated `.schist` storage too. Cloud virtual copies are not supported.

Storage is `.schist/variants/<capture filename>/<stable id>.psd` plus a JSON name
record. Layered edit data is duplicated, not the original capture file. Existing
`.schist/<capture filename>.psd` sidecars and histories retain their existing
format and location; no migration rewrites them. Copy creation and record updates
publish only complete writes. Deleted copies can be recovered by changing their
JSON `deleted` flag to `false` while Schist is closed. Back up the entire hidden
`.schist` directory alongside originals.

`make test-virtual-copies` checks legacy compatibility, independent identities,
thumbnail keys, history isolation, rename/delete safety, processing/export routing,
and collision-safe moves. New virtual-copy labels currently use explicit English
fallbacks in non-English catalogs pending translation review.
