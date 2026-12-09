# Passport / ID photos

`crates/engine/src/passport.rs` (layer L3, no UI dependencies) does the geometry and composes the
print sheet; `crates/engine/src/cmd/passport.rs` is the dispatch layer; the desktop UI adds a
**Passport Photo** tool to the tool rail where the chin→crown line is drawn.

Passport standards size the **head**, not the frame. Australia asks for 32–36 mm from chin to crown
on a 35–40 × 45–50 mm photo; Canada for 31–36 mm on 50 × 70 mm. No aspect-ratio crop can express
that, because the scale depends on how large the head happens to be in the photo — so the
measurement has to come from the picture itself. You draw the line, say what it must print at, and
the crop is solved for.

## Using it

1. Open a photo in Detail and pick **Passport Photo** in the tool rail (*Window ▸ Passport Photo*).
   The loupe shows the photo **uncropped**, as the Crop tool does: the line is measured against the
   whole frame, so a line drawn on an already-cropped view would be measured in the wrong one.
2. **Drag from the chin to the top of the head.** A bar at each end marks where the two points
   landed. A line too short to be a measurement is ignored.
3. Set **Head (chin to crown)**, **Photo width** and **Photo height** in millimetres. The readout
   below shows the output size in pixels and what the head will *really* measure — which differs
   from what you asked for only when the crop had to be pulled in to stay inside the photo.
4. **Apply Crop**, then **Export Photo…** (one photo) or **Export Print Sheet…** (copies tiled on a
   sheet). The settings persist, so the next person starts with the same ones.

**Use Export Photo…, not File ▸ Export.** The ordinary Export dialog writes the crop at full
resolution and the default ppi, which quietly undoes the sizing: a 35 × 45 mm crop comes out as a
1358 × 1746 px file at 240 ppi, i.e. 144 × 185 mm on paper. `passport.photo` writes 413 × 531 px
with 300 ppi recorded in the file.

## Sheets

A sheet holds as many copies as fit, and is **turned when that fits more on**: 35 × 45 mm gives 8 on
a 4×6 (4 across × 2 down, landscape), 40 × 50 mm gives 6, 50 × 70 mm gives 3. Cut ticks are drawn in
the margins only, lined up with every cut, so nothing is ever drawn over a photo; with the default
zero gap the photos butt together and one cut serves two.

Papers: `4x6`, `5x7`, `6x8`, `a6`, `a5`, `a4`, `letter`, or `sheetWidthMm` + `sheetHeightMm` for
anything else.

There is no printed scale bar, because the photos are their own reference: **if a cut photo does not
measure `widthMm`, the print was scaled.** That is the one thing to check, since many labs print
4×6 borderless with 1–2% overfill, which enlarges the image and takes the head out of spec. Ask for
actual size / no scaling.

## Commands

All four take the active photo. `chin` and `crown` are normalized (0..1) in the oriented, uncropped
frame — the coordinates the loupe overlays and `geometry.guides` already use.

| Command | Params | Does |
|---|---|---|
| `passport.plan` | `chin`, `crown`, sizes | Works out the crop **without applying it** (the panel's live readout) |
| `passport.crop` | `chin`, `crown`, sizes | Applies the crop and the straighten angle |
| `passport.photo` | `path`, `widthMm?`, `heightMm?`, `dpi?`, `quality?` | The photo alone at exactly that printed size |
| `passport.sheet` | `path`, `paper?`, sizes, `marginMm?`, `gapMm?`, `cutMarks?`, `copies?` | Copies tiled on a sheet |

Sizes are `headMm` (default 34), `widthMm` (35), `heightMm` (45), `dpi` (300), `crownTopMm` (default:
40% of the spare height, so there is a little more room below the chin than above the hair) and
`straighten` (default true — rotates so the drawn line stands upright).

`passport.plan` and `passport.crop` reply with `{rect, angle, width, height, headMm, shifted}`.
`headMm` is what the head will really measure, and `shifted` says the crop ran past an edge and was
moved, so the head is no longer centred.

From the CLI, end to end:

```sh
lightcraft-cli run --import photo.jpg \
  passport.crop 'chin=[0.497,0.561]' 'crown=[0.497,0.228]' headMm=34 widthMm=35 heightMm=45 \
  passport.sheet path=sheet.jpg paper=4x6
```

## What it does not do

- **Refuses rather than squashes.** A photo whose shape does not match `widthMm × heightMm` is
  rejected by `passport.photo` and `passport.sheet`; crop it first.
- **Refuses rather than invents margins.** If the head fills too much of the frame to leave the
  margins the printed size needs, the error says so: that means re-shooting wider, not changing a
  number.
- **One crop per photo.** Applying a second size replaces the first. To keep two (say Australian and
  Canadian), make a virtual copy first and crop each.
- **No background correction.** Uneven backdrop lighting is not touched, and most standards want a
  plain, shadow-free background.
- **No face detection.** `crates/faces` finds eyes, nose tip and mouth corners — none of which is the
  chin or the crown, and a face box excludes hair — so the measurement is the user's, not a guess.

## Checking a result

The geometry is exact, but a screen cannot show millimetres: on a Retina display "100%" means one
image pixel per screen point, which has no relationship to physical size. Verify with
*Preview ▸ Tools ▸ Adjust Size* with **Resample unticked** (it reads the dpi tag), or measure the
print. What the file should say: 35 × 45 mm at 300 dpi is **413 × 531 px**; a 4×6 sheet is
**1800 × 1200 px**.

Standards change and vary by country; confirm the current official requirement before submitting.
Geometry is all this does — background, lighting, expression and shadows are still the
photographer's problem.
