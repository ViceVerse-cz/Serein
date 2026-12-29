Captured source commit: `920746172b8224fe75fcfe963206693569116e3b`.

## Inbox mention badge and compact wrapping

The prior Inbox head was `7ee3e930510125c6e37e88e8d28458d4834f290f`. Earlier native [comparison captures](https://github.com/nglmercer/Serein/tree/f2602c2d652b09e29bdb1576bff930af6b920b6a/docs/pr-evidence/native-inbox/chat-preferences) used the Unreads fixture. These Mentions captures add a synthetic conversation with 103 mentions and short and long sender names to exercise the badge cap and wrapping explicitly.

The red badge renders `99+` before Jump. Its accessible label retains the full count and localized destination. Compact previews wrap beneath the header, and the full author remains visible with avatars on or off.

## Native Mentions captures

![Cozy at 1280 × 800](inbox-cozy-1280x800.png)

![Compact at 900 × 800](inbox-compact-900x800.png)

![Compact with avatars at 900 × 800](inbox-compact-avatars-900x800.png)

![Compact in light mode at 900 × 800](inbox-compact-light-900x800.png)

Captured the actual Serein Inbox in a standalone eframe/WGPU harness. The harness opened the Inbox and selected Mentions through AccessKit, then saved its native framebuffer. Linux cloud, Mesa llvmpipe Vulkan under Xvfb, 1× scale, 4 CPU quota and 16 GiB RAM limit. All state and images were synthetic. The fixture did not start a packaged Discord service session.

The capture harness verified the exact 103 count, destination, and both inline emoji through native AccessKit output in every screenshot. All 14 locked Inbox unit tests, strict UI Clippy and formatting passed.

Native framebuffer SHA-256 digests

- `inbox-cozy-1280x800.png` `d5cd18f998e6c26f8e44aaecd4b9fa09dbbe55ec01a2e02f3d80c24a0fa98afb`
- `inbox-compact-900x800.png` `5b063b5c733f930594e086565e0d95075c8394b5069c58d65f7a86a809f5f29e`
- `inbox-compact-avatars-900x800.png` `c84aca5e4c3bdda457daaaa7e368e8c7bc460f6daf5f269093f842b6b268197c`
- `inbox-compact-light-900x800.png` `6fe246e1dc8b06a55972e082265310e4943cbb6e9f633bb2ae902cb5f7ad9be1`
