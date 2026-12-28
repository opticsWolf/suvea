# Süvea style guide: colours, icons and illustrations

← [Specification Index](../README.md) | [Adaptive Layout](adaptive-layout.md)

How Süvea looks, and how to draw something new that fits. The values describe
the app as of 2026-12-26. If this page and the code disagree, the code counts:

| What | Where |
|---|---|
| App colours | `packages/ui/src/theme.rs` |
| Picture colours (`--il-*`), sizes, fonts | `packages/ui/assets/style.css` |
| Scenes and spots | `packages/ui/assets/illustrations/` |
| Mood, symptom and tile icons | `packages/ui/assets/icons/` |
| List of all pictures, and their tests | `packages/ui/src/ui/art.rs` |
| Outline icons | `packages/ui/src/ui/icons.rs` |

## 1. Character

Süvea is **calm, warm and matter-of-fact**. Pictures show people at ease with
their bodies. They help the text, and never judge, frighten or sell.

- **Soft, not childish:** round, layered shapes, but serious content.
- **Slightly feminist, body positive:** people are confident and act for themselves.
- **Honest:** estimates look like estimates, and blood is simply red.

## 2. The three styles

| | Aurora (default) | Bloom | Midnight (dark) |
|---|---|---|---|
| Mood | lavender, rose, teal | peach, terracotta, sage | dusk, muted |
| Background | `#f5f1ff` | `#fff6ee` | `#0d0b18` |
| Card | `#ffffff` | `#fffdf9` | `#1c1930` |
| Text | `#1c1433` | `#3b1f1b` | `#f5f2ff` |
| Quiet text | `#5d5474` | `#765249` | `#b5afcb` |
| Highlight gradient (`--g1`, `--g2`) | `#8348df` to `#c83b75` | `#c83659` to `#bf5724` | `#c4b5fd` to `#f9a8d4` |
| Highlight area (`--ac-fill`) | `#8348df` | `#be475c` | `#c4b5fd` |
| Highlight as text or line (`--ac`) | `#6d28d9` | `#b3263f` | `#c4b5fd` |
| Text on highlight (`--on`) | `#ffffff` | `#ffffff` | `#190f2e` |
| Corner radius | 26 px | 30 px | 22 px |
| Font | Plus Jakarta Sans | DM Sans, headings in Fraunces | Sora |

**Cycle colours** always mean the same thing and are never used as decoration
in the interface:

| Meaning | Token | Aurora | Bloom | Midnight |
|---|---|---|---|---|
| Period | `--p` | `#e11d48` | `#d02846` | `#fb7185` |
| Follicular phase | `--f` | `#c26a06` | `#b96a00` | `#fbbf24` |
| Fertile days | `--o` | `#0b7f76` | `#43775a` | `#2dd4bf` |
| Luteal phase | `--l` | `#7c3aed` | `#8a5299` | `#a78bfa` |

Rules:

- The gradient is for the main action, the `+` button, selected items and the
  Learn header. Use it sparingly.
- Text needs a contrast of at least **4.5:1**, along the whole gradient. A test
  checks this. Bloom's orange end cannot get lighter without failing it.
- `--ac` is for text and lines, `--ac-fill` for filled areas.
- Logged facts are solid. In the calendar and in Insights, estimates are pale,
  hatched or dashed, and they are always labelled as estimates.

## 3. Which kind of picture where

| Kind | Used for | Canvas | Shown at | File limit |
|---|---|---|---|---|
| **Hero scene** | header of Learn | 720 × 360 | full card width | 12 KB |
| **Scene** | article card and article header, one per article | 360 × 240 | card width, 3:2 | 12 KB |
| **Spot** | every section of an article, and its list of contents | 200 × 160 | 104 px and 50 px wide | 4 KB |
| **Category icon** | category titles in Learn | 48 × 48 | 30 px | 2 KB |
| **Mood icon** | Today, logging | 48 × 48 | up to 36 px | 2 KB |
| **Tile icon** | Your data, the three kinds of medical contact (`contact-practice.svg`, `contact-midwife.svg`, `contact-clinic.svg`), doctor's report (`tile-report.svg`) | 48 × 48 | 40 px | 2 KB |
| **Symptom icon** | symptom tiles and chips | 24 × 24 | 29 px, 22 px | 2 KB |
| **Outline icon** | navigation, buttons, settings | 24 × 24 | 22 px | – |

**Coloured or outline?** Things people *feel or read about* get a coloured
picture. Things people *operate* get an outline icon. Never mix both kinds in one row.
No emoji anywhere in the interface; the marks ✓ and ✦ are allowed.

## 4. Picture colours

Drawings use only these variables, never fixed colours. That way one file works
in all three styles. A name ending in `-s` is the shadow of the same colour, `-l`
the lighter one (in Midnight, `--il-c-l` is a darker teal).

| Variable | For | Aurora | Bloom | Midnight |
|---|---|---|---|---|
| `--il-bg-1` | main background | `#f1e9ff` | `#fdeee2` | `#2e2950` |
| `--il-bg-2` | second colour block | `#ddcdfb` | `#f9d5c3` | `#3e3669` |
| `--il-bg-3` | third block, arches | `#fbd8e2` | `#efdfe9` | `#57344f` |
| `--il-floor` | floor | `#e6d6fb` | `#f6dcc6` | `#252043` |
| `--il-sun` | sun, moon, light areas | `#fff3d9` | `#fff8e4` | `#cdb999` |
| `--il-line` | fine lines and dots | `#8f73cf` | `#c07a62` | `#a596d8` |
| `--il-ink` | eyes, brows, mouth | `#3a2960` | `#4c272b` | `#1d1634` |
| `--il-a`, `-s` | main clothing colour | `#ab90ea` `#8b6cd6` | `#dc8d7d` `#c06d60` | `#8f7bcf` `#705eae` |
| `--il-b`, `-s` | rose | `#f2a7bb` `#dc819d` | `#f5b9a8` `#e3978a` | `#c17d98` `#9d607c` |
| `--il-c`, `-s`, `-l` | leaves, teal or sage | `#8fc9c1` `#62a8a1` `#c3e4de` | `#a3c0a0` `#789d7b` `#d2e0c9` | `#579893` `#3d7776` `#315d66` |
| `--il-d`, `-s` | cream, sand | `#fbe6c6` `#f1cb9c` | `#fce4bb` `#f0c78c` | `#cfae91` `#ad8a70` |
| `--il-red`, `-s`, `-l` | blood, warmth, pain, hearts | `#d8405f` `#b52b4c` `#ee7f92` | `#cf3a4c` `#aa2a3c` `#e97f80` | `#c94863` `#9c3450` `#dd7f90` |
| `--il-blush` | cheeks | `#ee7d95` | `#ea7f7d` | `#cf6680` |
| `--il-n` | neutral mood | `#c3e4de` | `#cfdfc6` | `#7fb3ab` |
| `--il-l` | low mood | `#cfbcf7` | `#e3b9cf` | `#a998dc` |
| `--il-e`, `-s` | sad mood | `#a9c3ee` `#7f9fd6` | `#b9bfdf` `#939bc6` | `#8298cc` `#6379ad` |
| `--il-tear` | tear | `#3f7fc4` | `#4c78b4` | `#34609f` |

**People**

| Variable | For | Aurora | Bloom | Midnight |
|---|---|---|---|---|
| `--il-skin-1`, `-s` | light | `#fbdac8` `#f1bda6` | `#fcdcc8` `#f2bfa5` | `#dcb3a2` `#c09482` |
| `--il-skin-4`, `-s` | light to medium | `#efc69e` `#dcab7d` | `#efc598` `#dbaa77` | `#cda27e` `#b08663` |
| `--il-skin-2`, `-s` | medium | `#dba380` `#c48866` | `#d99f79` `#c18460` | `#b98468` `#9c6b53` |
| `--il-skin-3`, `-s` | dark | `#935f49` `#784938` | `#915c45` `#764634` | `#855644` `#6a4236` |
| `--il-hair-1`, `-l` | dark hair | `#41306b` `#66509e` | `#57313c` `#834f56` | `#171129` `#3f3365` |
| `--il-hair-2`, `-l` | red-brown hair | `#8b4a62` `#b06f85` | `#9a4a3c` `#c07560` | `#6d3950` `#935a70` |
| `--il-hair-3`, `-s` | grey: animals, clouds, metal | `#cfc5e6` `#aa9ccc` | `#dccfca` `#b9a59f` | `#a89fc4` `#8479a5` |

- **Pastel first.** Red is an accent: the drop, a heart, a sign of pain. It should
  never fill a scene.
- **Midnight stays dim.** No white or glaring areas; the brightest is `--il-sun`.
- A new colour has to be defined in all three styles. A test checks this.

## 5. Drawing

### Shapes

- Flat areas with **one shadow tone**. No gradients, textures or blur.
- No outline around whole figures. A darker line marks only what would otherwise merge, such as
  a sleeve, collar or fold.
- Round line ends and corners. Large, simple forms before details.
- Lay shapes over each other, and make it obvious **what is in front**. When someone holds
  something, the object is complete, the shoulder is complete, and the arm
  clearly goes around it.

### Line widths

| Where | Width |
|---|---|
| Scene: fine background lines | 1.4 |
| Scene: skin folds, fingers | 1.7 |
| Scene: hair strands, nose | 2.2 |
| Scene: mouth | 2.6 |
| Scene: brows | 3.2 |
| Scene: collar and cuffs | 4 |
| Mood icons: face | 2.6, brows on "low" and "sad" may differ |
| Tile and category icons | 3.4 to 4 |
| Symptom icons | 1.5 to 2.2 |
| Outline icons | 1.9 |

Lines inside a scaled group become thinner or thicker with it. Check how they look, not
only the number.

### How a scene is built

1. Background in `--il-bg-1`, one or two vertical colour blocks.
2. An arch or a sun disc behind the head, so the face stands out.
3. A few fine lines, dots or a curl in `--il-line`. Leave air around them.
4. One to three people, usually from the chest up. Head and hands stay inside the frame.
5. Large leaves at the lower edge.
6. **One** idea or object that carries the topic: drop, flower, moon phases, calendar.

Cards crop nothing, but they are small: the idea must be clear at 164 px width.

### Spots

An uneven soft shape in `--il-bg-1` (the moon uses `--il-bg-2`), a small sun or moon, **one** object, and
one or two leaves. People only as hands.

### Building blocks

The leaf is the signature shape. Reuse it instead of drawing a new one:

```svg
<g transform="translate(X Y) rotate(R) scale(S)">
  <path fill="var(--il-c)" d="M0 0C-30-18-34-62-6-100C22-78 28-30 0 0Z"/>
  <path fill="var(--il-c-s)" d="M0 0C-2-34-10-70-6-100C22-78 28-30 0 0Z"/>
</g>
```

Cream leaves use `--il-d` and `--il-d-s`, rose ones `--il-b` and `--il-b-s`.
The shape behind a spot:

```svg
<path fill="var(--il-bg-1)" d="M22 86C16 44 56 12 104 14C154 16 188 48 184 90C180 130 144 150 98 148C52 146 26 126 22 86Z"/>
<circle cx="146" cy="48" r="20" fill="var(--il-sun)"/>
```

## 6. People

- **Variety across the whole set:** skin tones, hair textures, face shapes and body sizes, fat bodies
  included, shown as normal. Belly, body hair and stretch marks are fine.
- **Not everyone looks feminine.** Not everyone who menstruates is a woman.
- **Faces:** simple and friendly. Mix open, lowered and laughing eyes. Mostly bare lips, red
  lipstick is the exception. Soft blush on both cheeks.
- **Hands:** a simple shape. Hands show three fingers, plus a thumb where it is visible. Never five separate fingers. Check them enlarged.
- **Poses:** resting, reading, talking, laughing, holding something. People do something for themselves.
- **Clothes:** plain and comfortable, no logos.

**Never:** sexualised poses, shame, disgust, diet or "ideal body" hints, slogans or
any text in a picture, brand names.

## 7. Medical content

- A picture must not claim anything the text does not say.
- Prefer a **metaphor** to half-correct anatomy: a flower for ovulation, moon phases for the cycle.
- Fertile days must never look safe or unsafe. No ticks, shields, traffic-light colours or
  anything that suggests contraception.
- Blood is red and calm: a drop, not a stain or a wound.
- Doctors look approachable, on the same level as the patient.

## 8. Icons

### Moods

Little fruits and buds with a face. Body colours run from warm to cool:

| Mood | Body | Sprout | Face |
|---|---|---|---|
| Good | rose `--il-b` | flower | laughing, eyes closed |
| Okay | cream `--il-d` | two leaves | calm smile, eyes closed |
| Neutral | mint `--il-n` | one upright leaf | open eyes, straight mouth |
| Low | lilac `--il-l` | drooping leaf | raised inner brows, mouth down |
| Sad | blue `--il-e` | hanging leaf | eyes closed, open mouth, tear |

The **expression** must tell moods apart, not the colour alone. Test in greyscale at 28 px.

### Symptoms

- Each tile and each detail has its own icon. One idea, ideally no more than five shapes.
- Two families: **heads** (headache, nausea, fatigue, acne, mood swings) and **body or thing**
  (cramps, bloating, breast tenderness, cravings, libido).
- `--il-red` marks the place or kind of discomfort. Bodies have full, natural shapes.
- On a selected chip, and in a selected circle in Insights, the icon sits on a rounded tile
  (`--icon-tile`), so red details stay visible: rosy white in Aurora, cream in Bloom, pale lilac
  in Midnight.
- *Bloating* and *cramps* share the same body; two arrows pushing outwards mean bloating, a bolt
  means cramps.
- Clothes reach the outline of the body, so no strip of skin shows beside them.

### Tiles

An object with one clear direction or meaning, at most one leaf or flower as decoration.
Export points up and out, import down and in.

### Outline icons

One colour (`currentColor`), no fill, width 1.9, round ends, on a 24 grid with about 3 units
of margin. They take the colour of the text around them.

## 9. Technical rules

- Hand-written SVG with a `viewBox`. On the root element: `fill="none" stroke-linecap="round" stroke-linejoin="round"`.
- Colours only as `fill="var(--il-…)"` or `stroke="var(--il-…)"`.
- Not allowed: ids, `<style>`, `<use>`, `<text>`, `<image>`, `<script>`, gradients that need an id, links,
  embedded files. Several pictures share one page, and ids would clash. Nothing may load from the internet.
- Pictures are decoration for screen readers (`aria-hidden`). The meaning is always also in the text.
- Any motion is small and stops with "reduce motion" and while the app is hidden or locked.

### Adding a picture

1. Save it as `scene-<article id>.svg`, `spot-<thing>.svg`, `mood-<name>.svg`, `sym-<name>.svg`,
   `tile-<name>.svg` or `cat-<name>.svg`.
2. Add one line to the list in `art.rs`.
3. Learn articles name their pictures in `packages/ui/content/learn/<article>.json`: `art` is the scene, `section_art`
   has one spot per section, without repeats. Everywhere else: `Illustration { art: Art::…, class: "…" }`.
4. Run `cargo test -p menstrual-ui`. The tests check size, colours, forbidden content and unused files.

## 10. Checklist

- [ ] Clear at its real size, not only enlarged
- [ ] Looked at in Aurora, Bloom **and** Midnight
- [ ] Enlarged: hands, faces, and every place where shapes overlap
- [ ] Clear what is in front and what is behind
- [ ] Pastel overall, red only as an accent
- [ ] Adds to the variety of people, and nobody is a cliché
- [ ] Says nothing medical that the text does not say
- [ ] Icons: distinguishable without colour, also when selected
- [ ] Checked with German text, 360 px width and text at 200 %
- [ ] Tests pass
