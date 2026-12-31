import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './styles.css'

const root = createRoot(document.getElementById('root')!)

// One HTML entry, two windows. Each loads only its own code.
if (location.hash === '#overlay') {
  document.documentElement.dataset.surface = 'overlay'
  void import('./overlay/OverlayHud').then(({ OverlayHud }) => root.render(<OverlayHud />))
} else {
  void import('./App').then(({ App }) =>
    root.render(
      <StrictMode>
        <App />
      </StrictMode>,
    ),
  )
}
