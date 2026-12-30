# Restoration design references

The six restoration states were drawn in Google Stitch in the project "Koma, all screens" (`projects/11299406532921107409`), using the Koma design system `assets/11202550344732195553`. Every picture and title in them is synthetic. The native screens were built in GPUI from these references and from [DESIGN.md](../../../DESIGN.md), then captured by the journey "pages are enhanced from the reader details and a library selection" in a sandboxed test app with a seeded home folder.

| State | Stitch screen | Stitch export | Native capture |
| --- | --- | --- | --- |
| Enhance sheet in the reader | `edbde5037f1545298c354ff0675f5ce9` | [recipe](stitch/recipe.jpg) | [1366×768 dark](native/enhance-sheet-1366x768-dark.jpg), [800×600 light](native/enhance-sheet-800x600-light.jpg), [Enlarge on](native/enhance-sheet-upscale-1366x768-light.jpg) |
| First-use setup | `8799bf93ee9249cfab95d68170e4956f` | [setup](stitch/setup.jpg) | [1366×768 dark](native/enhance-setup-1366x768-dark.jpg), [800×600 light](native/enhance-setup-800x600-light.jpg) |
| Comparison with mask | `5d27da83e7ab4e268105f53e8c9dc87e` | [compare](stitch/compare.jpg) | Windows, RTX 5080, real result: [mask on](native/windows-compare-mask-rtx5080-dark.jpg), [split moved](native/windows-compare-split-rtx5080-dark.jpg) |
| Enhancing in Downloads | `cced9708b1b04708a803dde7cb42bd6b` | [jobs](stitch/jobs.jpg) | [800×600 light](native/enhance-jobs-800x600-light.jpg) |
| Library selection | `3dfeee58ccaa4db3a4ea24f5a17baed9` | [library](stitch/library.jpg) | [picked bar](native/enhance-picked-1366x768-light.jpg), [sheet for books](native/enhance-books-800x600-dark.jpg) |
| Settings, Enhancement | `31a65bd950cd47f19de7766500be4278` | [settings](stitch/settings.jpg) | [1366×768 dark](native/enhance-settings-1366x768-dark.jpg) |

The Windows captures come from the packaged `0.4.0-alpha.5` (`0a8ddfc53cb1`) release build driven through UI Automation on an RTX 5080 with published models (`hentai-mrcnn-268`, `moss_i2i_decensor_v2`, Real-CUGAN 2×), using Pepper&Carrot pages (CC-BY 4.0, David Revoy) carrying synthetic mosaics: the [chosen version in the reader](native/windows-reader-enhanced-dark.jpg), the [export imported back](native/windows-library-reimported-dark.jpg) and [that book open](native/windows-reimported-reader-dark.jpg).

## Where native and Stitch differ, on purpose

- Stitch drew a download list with one row per part during setup. The runtime reports one phase at a time (checking, downloading an item, installing, testing, activating), so the native card shows the total to download, the space it takes, free space and the current phase in words, with one progress meter.
- Stitch used a slider for deblur strength and a separate Apply button for the comparison. Natively strength is a stepper in tenths, which the keyboard can reach, and "Use this version" sits in the footer beside Discard and Export….
- Stitch stacked thumbnails for versions. Natively the versions are a text list (seed, size, steps, chosen), which stays legible at 800×600 and is reachable by keyboard.
- Stitch's Library bar also offered Add to folder, Favorite and Remove. The native bar offers only Enhance… and Clear, because the other actions already exist per book and were not part of this change.
