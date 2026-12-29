# DSH Tunnel Artifact Preview 配套插件

在使用 DSH Tunnel 控制远程 DSH 时，安全地在当前设备浏览器中预览远程会话生成的 HTML、HTM、SVG、PNG、JPG、JPEG、WebP、GIF 和 AVIF 文件。

这是 DSH Tunnel 主项目内的配套组件，源码位于 `plugins/artifact-preview`；它不作为独立产品使用。

插件复用 DSH 原有的“产物”文件行和收尾回复中的产物文件提及。缺少原生预览能力时会显示兼容预览按钮。仅由 DSH Tunnel 标记的远程页面会启用预览接管；直接使用本机 DSH 时，界面和打开行为保持不变。

[English](README.en.md)

新版 DSH 具备对应格式的原生文档预览能力时，优先使用右侧栏，保留原生文件行、正文链接和交付卡片。旧版或缺少对应渲染器时继续使用独立兼容预览。原生预览支持的格式、关联资源和读取限制由 DSH 决定；下列限制仅适用于插件的兼容预览。

## 用户安装

优先使用 DSH Tunnel 客户端“设置 → 远程产物预览插件”中的安装入口。需要安装到另一台设备时，从 DSH Tunnel Release 下载插件包，在运行目标 DSH 的设备上执行：

```bash
dsh plugin --profile web add ./dsh-plugin-artifact-preview-0.1.15.tgz
```

重启 DSH 后生效。卸载时运行：

```bash
dsh plugin --profile web remove dsh-plugin-artifact-preview
```

## 范围

- 支持单文件 HTML、HTM、SVG，文本文件上限 5 MiB。
- 支持 PNG、JPG、JPEG、WebP、GIF、AVIF，图片文件上限 20 MiB，并校验文件头。
- 预览仅允许读取会话创建目录内的普通文件。
- 预览页禁止外部网络、表单、弹窗、顶层跳转和下载。
- 未支持的文件继续使用 DSH 原有打开方式。
- 只接管 DSH 已识别的产物文件提及；普通网址、任意文本和其他文件链接保持原有行为。

## 开发

支持 DSH Web `0.2.1-rc.2`、`0.2.2-rc.5`、`0.3.0-rc.4`、`0.3.0-rc.5` 和 `0.4.0-rc.1`。上述 0.3 和 0.4 版本要求 Node.js `^24.22.3 || >=26.13.1`。在本目录中运行：

```bash
npm run build
npm run check
npm test
```
