import './utils/serverStorage.js' // first: a test build namespaces localStorage before anything reads it
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { MantineProvider } from '@mantine/core'
import '@mantine/core/styles.css'
import './index.css'
import App from './App.jsx'
import { ImagesProvider } from './components/EntityIcon.jsx'
import { theme, cssVariablesResolver } from './theme.js'
import { installSnapshotBridge } from './utils/characterSnapshots.js'

installSnapshotBridge()


createRoot(document.getElementById('root')).render(
  <StrictMode>
    <MantineProvider theme={theme} cssVariablesResolver={cssVariablesResolver} defaultColorScheme="auto">
      <ImagesProvider>
        <App />
      </ImagesProvider>
    </MantineProvider>
  </StrictMode>,
)
