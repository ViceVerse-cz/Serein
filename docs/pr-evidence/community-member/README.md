# Community member UI evidence

Captured from source commit `40f7fa5ceef08460e44e536a5b06dda167c0bd46` in a local Linux Cloud build of the standalone eframe/WGPU evidence renderer. The renderer used Serein’s actual MessagingUi and the desktop’s existing offline onboarding fixture, with Xvfb and Vulkan llvmpipe at 1× scale. It used synthetic data and no Discord account. The packaged desktop application was outside this capture.

| Screenshot | Viewport | Observed state |
| --- | --- | --- |
| [Server Guide](server-guide.png) | 1280 × 1000 | One of three guide tasks complete, with resources and the welcome message visible. |
| [Browse Channels](browse-channels.png) | 1280 × 1000 | Default channel labels and category follow controls. |
| [Confirmed answer](answer-confirmed.png) | 1280 × 1200 | AccessKit selected Purple and clicked Save. One synthetic answer write and one confirmation read completed, and Save and Discard became inactive. |

The source passed 1,248 locked unit tests across client-core, Gateway, protocol and UI, plus all 10 guild-outage integration tests. Four UI tests were ignored by the suite. Strict Clippy and formatting passed. The captures illustrate the UI flow. The outage tests cover retention and no replay.
