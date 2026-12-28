import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './index.css'
import App from './App.tsx'

if (import.meta.env.DEV) {
  Promise.all([import("./api/auth/auth.ts"), import("./api/catalogue/catalogue.ts"), import("./api/settings"), import("./api/cart/cart.ts")])
    .then(([auth, catalogue, settings, cart]) => Object.assign(window, { auth, catalogue, settings, cart }));
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
)
