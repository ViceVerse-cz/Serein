# Native Inbox chat preferences

These unmodified native eframe/WGPU framebuffer captures show the actual Serein MessagingUi on the reviewed source patch `edb0b8ee7dad5c29bbb7f032bc4e088f5ce853f972edf7ea20b8be93847e0c61`, applied to `440e788d296619eceb66cf28c6bd92f73e9373ec` (source commit `4fe32e828ab0cb51a83a75129f181c9af6432615`, tree `178952e5b9b7bb720425c47ba13cba8883c5b096`). They demonstrate the Unreads wording, removed tab descriptions and paging controls, and normal chat typography with cozy or compact author layout and the compact avatar preference. The prior [card layout evidence](../discord-cards/README.md) is retained for comparison.

| Setting | Native capture |
| --- | --- |
| Cozy, 1280 × 800 | [Screenshot](Serein-1695-round2-cozy-1280x800.png) |
| Compact, avatars off, 900 × 800 | [Screenshot](Serein-1695-round2-compact-no-avatars-900x800.png) |
| Compact, avatars on, 900 × 800 | [Screenshot](Serein-1695-round2-compact-avatars-900x800.png) |

The synthetic offline Inbox fixture was captured in disposable cloud Linux using Xvfb and Vulkan llvmpipe through the actual eframe renderer. Captures were inspected at native resolution. No live account, history fetch, microphone, credentials, hardware FPS, light-mode or packaged runtime verification is claimed. The read-only preview uses bounded already-observed text and local avatar initials; it does not load additional media or make message/profile interactions available.

Validation: 271 client-core tests passed, 778 UI tests passed (4 pre-existing ignored), scoped strict all-targets Clippy and formatting passed with temporary transport-disabled manifests; those manifests are not in the source commit. The real egui wheel traversal covers 125 channels, including a later row whose activity rises above the original cursor. Mark-visible is bounded to the intersection of rendered prior/current viewport IDs, capped at 50 and revalidated before dispatch. Delayed authoritative acknowledgements clear only confirmed failure targets. The independent source reviewer approved the exact patch. Normal-feature hosted CI is still required.

SHA-256:
- cozy: `58b8ead52fb222d2521e464210c6300ddce017b950352e862757229ca8aa7520`
- compact without avatars: `3627a57634961080aa2a7a67c72a39eaa35a5782dc03f88449470622efb61b75`
- compact with avatars: `8e2a67ea937eb0762957221488a61d5d68126c55ae25f7097c598d842ab215a1`
