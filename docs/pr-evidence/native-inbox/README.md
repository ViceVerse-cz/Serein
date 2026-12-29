# Native Inbox popover evidence

The screenshots are unmodified 1280 × 800 native eframe/WGPU framebuffer captures
from the actual Serein MessagingUi at commit `cf1d3221c5be6039f25c588b4b8f8097a2b93396`
(tree `331e7ee354fc6fc358ea729eeba20f2faf987f92`), using the repository's
synthetic `notification_demo_state`. Both screenshots were inspected at full
resolution. The later test-only localization revision does not affect rendering.

- `dark-unread.png`: Dark appearance, native title bar fallback, Inbox anchored
  beneath the top-right conversation-header icon; Unread selected.
- `light-mentions.png`: Light appearance, the same anchor, Mentions selected.

The renderer used the pinned Rust 1.100.1 toolchain on a disposable free Linux VM
with Xvfb and Mesa llvmpipe software Vulkan. It performed real AccessKit clicks
on the Inbox button and Mentions tab, then used the eframe screenshot callback.
Only synthetic data was rendered; no real account, network service adapters,
microphone, saved preferences or credentials were opened. Background placeholder
member rows and sample media are part of the synthetic fixture. The standalone
native renderer does not include the packaged application's complete transport
or media stack. These images are not live Discord interoperability or performance
evidence. A separate baseline screenshot of the prior source without Inbox is
not available; the two images document the implemented popover states.

## Reproduce

In a disposable clone of the captured commit, add the evidence renderer as
a temporary workspace member. No source edits to the production UI are needed.

```sh
git checkout cf1d3221c5be6039f25c588b4b8f8097a2b93396
# Copy renderer.rs and renderer.toml from this evidence directory (from the
# current PR revision) into crates/inbox-renderer/src/main.rs and Cargo.toml.
# Temporarily retain serde_json but omit the unrelated client-core transport.
sed -i 's/^default = \["transport"\]/default = ["dep:serde_json"]/' crates/client-core/Cargo.toml
CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2 cargo build -p inbox-renderer
Xvfb :97 -screen 0 1440x900x24 -nolisten tcp &
export DISPLAY=:97 WGPU_BACKEND=vulkan LIBGL_ALWAYS_SOFTWARE=1
target/debug/inbox-renderer --out=dark-unread.png
target/debug/inbox-renderer --light --mentions --out=light-mentions.png
```

The new renderer-only package changes the disposable clone's Cargo.lock for
that package; the evidence source and production UI were unchanged.

SHA-256:

- dark-unread.png: `df3f8a10bfe77d25df3fd04842802fe0a8f6a43d17bd0aafa1482a1b5c262b5a`
- light-mentions.png: `b5b4053a717be2b9d8e99e87d32c60cdb9901326ed0069db4b5130ecc2b78f95`
