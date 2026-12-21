# Whiteboard files

A whiteboard is a JSON file named `something.vouyboard.json`. The side panel and the agent work on the same file: when either one saves, the other sees it within a second.

```json
{
  "type": "vouyboard",
  "version": 1,
  "items": [
    { "id": "i1", "kind": "box", "x": 0, "y": 0, "w": 160, "h": 90, "text": "Web app", "color": "blue", "fill": true },
    { "id": "i2", "kind": "note", "x": 220, "y": 0, "w": 160, "h": 120, "text": "Ask about caching", "color": "yellow" },
    { "id": "i3", "kind": "arrow", "from": [160, 45], "to": [220, 45], "color": "ink" }
  ]
}
```

Positions are in pixels at 100% zoom. `x` grows to the right and `y` grows down. Later items are drawn on top.

| kind | place | notes |
| --- | --- | --- |
| `box` | `x`, `y`, `w`, `h` | rounded rectangle, `text` in the middle |
| `ellipse` | `x`, `y`, `w`, `h` | `text` in the middle |
| `text` | `x`, `y`, `w`, `h` | plain words, wrapped at `w` |
| `note` | `x`, `y`, `w`, `h` | sticky note, always filled |
| `arrow` | `from`, `to` as `[x, y]` | head at `to`, `text` beside the middle |
| `pen` | `points` as `[[x, y], ...]` | a freehand line |

- `id` is any text, once per file. A missing id is added on the next save.
- `color` is `ink`, `red`, `orange`, `yellow`, `green`, `blue`, `purple` or `#rrggbb`. The named colors adjust to light and dark themes.
- `fill` is `true` or left out. It applies to `box` and `ellipse`.
- `w` and `h` may be left out.
- `about` is a reminder of this format inside the file. It is rewritten on every save.

Fields and kinds the app does not know are kept as they are. A board holds up to 5,000 items.
