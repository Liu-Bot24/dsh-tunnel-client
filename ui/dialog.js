// Safari 15.0–15.3 lacks native modal dialogs. Keep focus and Escape local.
if (!document.createElement('dialog').showModal) {
  let modal = null
  let previous = null
  const shell = document.querySelector('.app-shell')
  for (const dialog of document.querySelectorAll('dialog')) {
    dialog.setAttribute('role', 'dialog')
    dialog.setAttribute('aria-modal', 'true')
    Object.defineProperty(dialog, 'open', { get: () => dialog.hasAttribute('open') })
    dialog.showModal = () => {
      if (modal) return
      previous = document.activeElement
      modal = dialog
      dialog.setAttribute('open', '')
      document.body.classList.add('modal-visible')
      shell.setAttribute('aria-hidden', 'true')
      dialog.querySelector('button, input').focus()
    }
    dialog.close = () => {
      if (!dialog.open) return
      modal = null
      dialog.removeAttribute('open')
      shell.removeAttribute('aria-hidden')
      document.body.classList.remove('modal-visible')
      previous?.focus()
      dialog.dispatchEvent(new Event('close'))
    }
  }
  document.addEventListener('keydown', e => {
    if (!modal) return
    if (e.key === 'Escape') { e.preventDefault(); modal.close(); return }
    if (e.key !== 'Tab') return
    const fields = Array.from(modal.querySelectorAll('input, button'))
      .filter(el => !el.disabled && el.getClientRects().length)
    const first = fields[0], last = fields[fields.length - 1]
    if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus() }
    else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus() }
  })
  document.addEventListener('focusin', e => {
    if (modal && !modal.contains(e.target)) modal.querySelector('button, input').focus()
  })
}
