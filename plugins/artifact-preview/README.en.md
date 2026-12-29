# DSH Tunnel Artifact Preview Companion Plugin

Safely preview HTML, HTM, SVG, PNG, JPG, JPEG, WebP, GIF, and AVIF files produced by a remote DSH session in the browser on the controlling device.

This is a companion component maintained inside the DSH Tunnel repository under `plugins/artifact-preview`; it is not a standalone product.

The plugin reuses DSH's existing Produced row and artifact mentions in the closing response. A compatibility button appears for formats without native support. Preview interception is enabled only on remote pages marked by DSH Tunnel. Direct local DSH use keeps the stock UI and open behavior.

[简体中文](README.md)

When DSH provides native document preview for a file type, use its right sidebar and preserve native file rows, prose links, and declared-file cards. Older versions or formats without a native renderer retain the standalone compatibility preview. Native formats, related resources, and read limits are controlled by DSH; the limits below apply only to the compatibility preview.

## User Installation

Prefer the install action under **DSH Tunnel → Settings → Remote Artifact Preview Plugin**. To install it on another device, download the plugin package from the DSH Tunnel Release and run this command on the device that hosts the target DSH instance:

```bash
dsh plugin --profile web add ./dsh-plugin-artifact-preview-0.1.15.tgz
```

Restart DSH after installation. To uninstall:

```bash
dsh plugin --profile web remove dsh-plugin-artifact-preview
```

## Scope

- Supports self-contained HTML, HTM, and SVG files up to 5 MiB.
- Supports PNG, JPG, JPEG, WebP, GIF, and AVIF images up to 20 MiB with file-signature verification.
- Reads only regular files inside the session creation directory.
- Blocks external network access, forms, popups, top-level navigation, downloads, and object loading inside previews.
- Unsupported files keep DSH's stock open behavior.
- Only artifact mentions already recognized by DSH are intercepted; ordinary URLs, arbitrary text, and other file links keep their stock behavior.

## Development

Supported DSH Web versions are `0.2.1-rc.2`, `0.2.2-rc.5`, `0.3.0-rc.4`, `0.3.0-rc.5` and `0.4.0-rc.1`. For these 0.3 and 0.4 releases use Node.js `^24.22.3 || >=26.13.1`. Run these commands in this directory:

```bash
npm run build
npm run check
npm test
```
