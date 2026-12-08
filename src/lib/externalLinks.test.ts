import { describe, expect, test } from "bun:test";
import { externalUrl } from "./externalLinks";

const APP = "http://tauri.localhost";

describe("externalUrl", () => {
  test("web and mail links go to the browser", () => {
    expect(externalUrl("https://github.com/owner/repo/pull/1", APP)).toBe("https://github.com/owner/repo/pull/1");
    expect(externalUrl("http://localhost:5173/", APP)).toBe("http://localhost:5173/");
    expect(externalUrl("  https://example.com/a b ", APP)).toBe("https://example.com/a%20b");
    expect(externalUrl("mailto:someone@example.com", APP)).toBe("mailto:someone@example.com");
  });

  test("in-page anchors and the app's own pages are not opened", () => {
    expect(externalUrl("#section", APP)).toBeNull();
    expect(externalUrl("/settings", APP)).toBeNull();
    expect(externalUrl("src/app.ts", APP)).toBeNull();
  });

  test("schemes that could run something are never opened", () => {
    expect(externalUrl("javascript:alert(1)", APP)).toBeNull();
    expect(externalUrl("file:///C:/Windows/System32/calc.exe", APP)).toBeNull();
    expect(externalUrl("C:\\Users\\me\\notes.txt", APP)).toBeNull();
    expect(externalUrl("ms-settings:privacy", APP)).toBeNull();
  });

  test("an empty link opens nothing", () => {
    expect(externalUrl("", APP)).toBeNull();
    expect(externalUrl(null, APP)).toBeNull();
    expect(externalUrl(undefined, APP)).toBeNull();
  });
});
