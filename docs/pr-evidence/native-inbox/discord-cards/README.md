# Native Inbox cards: before and after

These are unmodified native eframe/WGPU framebuffer captures of the actual Serein MessagingUi, using matched synthetic data in the dark Unread Inbox at 1280 × 800 and 900 × 800. The baseline source is `3e5135fde66068287148945ddf0265ca4d5610b5`; the candidate source is `3188109c57ce6e30ec233ef2db22e194988843a7` (tree `38b78242c214c3480850b2c594113cc7e1b3585e`, reviewed source patch SHA-256 `9351b8ba5752e32ff88c11608d14773a38817ba9f63150476a4cf0fb3324bbcd`). The candidate introduces bounded previews using already-loaded conversation windows. The baseline renderer used the same synthetic conversation/message scenario with the previous compact list.

| Viewport | Before | After |
| --- | --- | --- |
| 1280 × 800 | [Before](before-1280x800.png) | [After](after-1280x800.png) |
| 900 × 800 | [Before](before-900x800.png) | [After](after-900x800.png) |

The renderer ran in a disposable cloud Linux environment (4 CPU, 16 GiB) using Xvfb and Mesa llvmpipe software Vulkan. The actual rendered images were inspected at native resolution. Only synthetic data was used; no live Discord account, microphone or saved credentials were accessed. The temporary standalone capture build omits the unrelated transport/media stack. No hardware FPS, packaged-app performance, light-mode capture or live interoperability is claimed. These captures supersede the layout evidence from the earlier popover revision for the current dark Inbox change.

Validation of the candidate: 271 client-core tests passed; 775 UI tests passed and 4 ignored; strict scoped Clippy and independent review passed using the temporary transport-disabled synthetic configuration. Normal-feature hosted CI remains pending.

SHA-256:

- before-1280x800.png: `d015f08fc39aa5e6f7f21ea3aa02f9eac4daa54054c0627ababd913a264d0c84`
- after-1280x800.png: `bc2525e085acdf6eeac272d0d42c64b8ce2e8823a4b113ace5ca5a61dbb6aebc`
- before-900x800.png: `eaecca2779c6adecf21ce814ec77ab47f55bfd484a99d83c12897d25e37663b7`
- after-900x800.png: `5cc385c47e4edc5c1b00f238242e02c805016d7602207b3cc6e89ea97fcfc286`
