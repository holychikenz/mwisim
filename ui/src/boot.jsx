// The app itself, imported by main.jsx once the wasm is ready: modules below here use Rust values as they load.
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { MantineProvider } from '@mantine/core'
import '@mantine/core/styles.css'
import './index.css'
import App from './App.jsx'
import { ImagesProvider } from './components/EntityIcon.jsx'
import { theme, cssVariablesResolver } from './theme.js'

createRoot(document.getElementById('root')).render(
  <StrictMode>
    <MantineProvider theme={theme} cssVariablesResolver={cssVariablesResolver} defaultColorScheme="auto">
      <ImagesProvider>
        <App />
      </ImagesProvider>
    </MantineProvider>
  </StrictMode>,
)
