import './utils/serverStorage.js' // first: a test build namespaces localStorage before anything reads it
import { initWasm } from '../../shared/wasm.js'
import { installSnapshotBridge } from './utils/characterSnapshots.js'

installSnapshotBridge() // before the wait: the userscript may post at any time

function showBootError(error) {
  console.error(error)
  const box = document.createElement('p')
  box.setAttribute('role', 'alert')
  box.textContent = `csim could not start: its engine failed to load (${error?.message || error}). Reload the page. If you built this yourself, run ./build.sh wasm ui.`
  document.getElementById('root').replaceChildren(box)
}

initWasm().then(() => import('./boot.jsx')).catch(showBootError)
