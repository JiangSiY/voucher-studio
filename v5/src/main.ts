import { createApp } from "vue";
import App from "./App.vue";
import AuthGate from "./AuthGate.vue";
import { loadAll } from "./store";
import "./app.css";

type AuthStatus = {
  needsSetup: boolean;
  authenticated: boolean;
  authRequired?: boolean;
};

async function boot(): Promise<void> {
  try {
    const response = await fetch("/api/auth/status", { credentials: "same-origin" });
    const status = (await response.json()) as AuthStatus;
    if (status.authRequired && (status.needsSetup || !status.authenticated)) {
      createApp(AuthGate, { needsSetup: status.needsSetup }).mount("#app");
      return;
    }
  } catch {
    // Backend down: still mount the app; pages show the load error.
  }
  try {
    await loadAll();
  } catch {
    // The store keeps `loadError`; App still renders the shell.
  }
  createApp(App).mount("#app");
}

void boot();
