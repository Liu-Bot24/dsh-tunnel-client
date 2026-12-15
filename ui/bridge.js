(() => {
  if (window.__initialTheme) document.documentElement.dataset.theme = window.__initialTheme
  const { core, event } = window.__TAURI__
  const invoke = async (name, args) => {
    try { return await core.invoke(name, args) }
    catch (error) { throw new Error(error?.kind === 'user' ? error.message : '') }
  }
  const listen = (name, callback) => {
    const off = event.listen(name, ({ payload }) => callback(payload))
    return () => off.then(unsubscribe => unsubscribe())
  }
  window.dshTunnel = Object.freeze({
    listEndpoints: () => invoke('endpoints_list'),
    saveEndpoint: input => invoke('endpoints_save', { input }),
    deleteEndpoint: id => invoke('endpoints_delete', { id }),
    confirmDeleteEndpoint: id => invoke('endpoints_confirm_delete', { id }),
    getSettings: () => invoke('settings_get'),
    saveSettings: input => invoke('settings_save', { input }),
    inspectCompanionPlugin: () => invoke('companion_plugin_status'),
    installCompanionPlugin: () => invoke('companion_plugin_install'),
    uninstallCompanionPlugin: () => invoke('companion_plugin_uninstall'),
    showCompanionPluginPackage: () => invoke('companion_plugin_show_package'),
    startTunnel: id => invoke('tunnels_start', { id }),
    stopTunnel: id => invoke('tunnels_stop', { id }),
    inspectSshPairing: id => invoke('ssh_pairing_inspect', { id }),
    pairSshHost: input => invoke('ssh_pairing_pair', { input }),
    copyAccessLink: id => invoke('endpoints_copy_link', { id }),
    openEndpoint: id => invoke('endpoints_open', { id }),
    startLocalDsh: () => invoke('local_dsh_start'),
    saveLocalDsh: input => invoke('local_dsh_save', { input }),
    stopLocalDsh: () => invoke('local_dsh_stop'),
    openLocalDsh: () => invoke('local_dsh_open'),
    onTunnelState: cb => listen('tunnels:state', cb),
    onLocalDshState: cb => listen('local-dsh:state', cb),
    onEndpointsChanged: cb => listen('endpoints:changed', cb),
  })
  document.addEventListener('contextmenu', e => {
    if (!e.target.closest('input, textarea')) e.preventDefault()
  })
})()
