import type { ForagerDesktopApi } from "../shared/types";

declare global {
  interface Window {
    forager: ForagerDesktopApi;
  }
}

export {};
