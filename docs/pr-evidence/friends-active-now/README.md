# Friends Active Now

The Friends view groups the primary received activity and any confirmed call or streaming status from a visible server voice channel in a single card per eligible friend. The right sidebar appears on the Online and All tabs when the available content width accommodates it. At 900 × 800, the Friends list keeps its original layout.

These captures use Linux cloud software rendering, the actual Serein Friends view, and offline synthetic data. The test harness exercised the normal Home → Friends view through `MessagingUi::show` with the Friends demo fixture. Both revisions received the same synthetic game, listening, call and stream metadata. The baseline fixture was seeded in the harness before the new demo data was added to Serein. The harness did not start the full packaged desktop process or connect to Discord.

## Native captures

| Viewport and theme | Before | After |
| --- | --- | --- |
| 1320 × 850, dark | [Friends](before-1320x850.png) | [Friends with Active Now](after-1320x850.png) |
| 900 × 800, dark | [Friends](before-900x800.png) | [Friends with the sidebar hidden](after-900x800.png) |
| 1320 × 850, light | | [Friends with Active Now](after-light-1320x850.png) |

The narrow before and after PNGs are byte-identical. The wide captures show a voice-only friend, a friend with both a game and stream, a listening activity and a game-only friend. The capture rig ran at 1× scale on native eframe/WGPU, Xvfb and Mesa llvmpipe Vulkan. The cloud instance had a 4-CPU quota and a 16 GiB memory limit.

## Source and hashes

Baseline `b0c15fdebeaca21719d6e6972e2100eee8ed55e0` and candidate `0d627dbd2fe819da7f7ff422c7e00d569d399b3e`.
- `before-1320x850.png` `8eed6466967034483cc412dc5f9b4d3469bb4424b791d3d1ab90949cf607d92a`
- `after-1320x850.png` `5f4d4365ace4b957c8b0847cf67bf0875c56deb6dda1b99b57a576b952756178`
- `before-900x800.png` `afd0352675db8b4ff5f9b6a65f40afd18d5911faacb904d6d5ff907c4fcfdb94`
- `after-900x800.png` `afd0352675db8b4ff5f9b6a65f40afd18d5911faacb904d6d5ff907c4fcfdb94`
- `after-light-1320x850.png` `421b54a360a2b0d064be89036f1b79185acecab1746a0a8e15d6a8f2ffeeaaf1`
