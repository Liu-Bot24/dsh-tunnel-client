// On high-refresh WebView2 displays, even identical subpixel poses can cost
// a compositor submission every refresh. Sample the original CSS keyframes
// on the compositor timeline, without a JS render loop or style mutations.
if (window.chrome?.webview) {
  const whale = document.querySelector('.whale-decoration')
  whale.addEventListener('animationstart', event => {
    if (!['whale-drift', 'whale-bubbles'].includes(event.animationName)) return
    const animation = event.target.getAnimations().find(a => a.animationName === event.animationName)
    const effect = animation?.effect
    if (!effect?.updateTiming) return

    // The fastest bubble travels under 12 CSS px/s. At 8 samples/s, rounding
    // time to the nearest sample keeps the error below 0.75 CSS px.
    // Both periods give a whole number of samples per quarter cycle.
    const samples = effect.getComputedTiming().duration * 8 / 1000
    effect.updateTiming({ easing: `steps(${samples}, end)`, iterationStart: 0.5 / samples })
  })
}
