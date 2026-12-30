# Channels and Roles follow-up

The standalone eframe/WGPU renderer captured the real Serein view at source commit `7ff66157828a03dcac7e10038913bc2729d42dfb` in Xvfb with Vulkan llvmpipe at 1× scale. It used the existing offline onboarding fixture with a synthetic role catalog. It instantiated no Discord transport and did not launch the packaged desktop app.

- [Browse Channels](browse-channels.png) (1280 × 1000) shows the corrected sentence and matching side insets.
- [Customize](customize.png) (1280 × 1200) shows Purple and Design · Voice Lounge under their respective questions. AccessKit selected Purple and activated Save. The fixture observed one answer write and one confirmation read.

The [previous Browse and Customize images](../README.md) remain available for comparison. The reviewed follow-up also passed the narrow 260-point tab interaction check and the catalog test across all 15 locales.
