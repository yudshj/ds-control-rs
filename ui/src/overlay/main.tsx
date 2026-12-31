import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { OverlayHud } from './OverlayHud'

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <OverlayHud />
  </StrictMode>,
)
