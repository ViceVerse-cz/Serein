# Media Favorites evidence

- `before.png` / `after.png`: synthetic workspace showing the per-media stars
  (gold once saved) and the composer star.
- `picker-before.png` shows the previous picker layout on the feature branch.
- `picker.png`: the open native composer picker — All / Images / Videos /
  Audio / Files tabs, live search and host-drawn thumbnails — over the same
  synthetic workspace. All media is synthetic demo artwork; no live Discord
  data is shown.

Capture `picker.png` with the offline preview harness (synthetic fixture, no
account session):

```sh
cargo run --locked -p serein --features demo --example profile_preview -- \
  --demo --page=media-picker --width=1600 --height=900 \
  --output=docs/pr-evidence/media-favorites/picker.png
```
