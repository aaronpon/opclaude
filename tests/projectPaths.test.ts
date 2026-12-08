import { describe, expect, test } from "bun:test";
import { buildProjectPathIndex, projectIdForPath, recentProjects } from "../src/lib/projectPaths";

describe("recentProjects", () => {
  const p = (id: string, created_at: number, most_recent_session?: number, path = "C:\\" + id) => ({ id, path, created_at, most_recent_session });
  test("newest session first, falling back to when the folder was created", () => {
    const list = [p("old", 100, 200), p("new", 50, 900), p("never", 500)];
    expect(recentProjects(list, 10).map((x) => x.id)).toEqual(["new", "never", "old"]);
  });
  test("keeps at most count and skips projects without a path", () => {
    const list = [p("a", 1, 3), p("b", 1, 2, ""), p("c", 1, 1), p("d", 1, 0)];
    expect(recentProjects(list, 2).map((x) => x.id)).toEqual(["a", "c"]);
  });
});

describe("projectIdForPath", () => {
  const index = buildProjectPathIndex([
    { id: "C--Users-me-opcode", path: "C:\\Users\\me\\opcode" },
    { id: "C--Users-me-Desktop-my-app", path: "C:\\Users\\me\\Desktop\\my-app" },
  ]);
  test("finds the project with that path", () => {
    expect(projectIdForPath("C:\\Users\\me\\opcode", index)).toBe("C--Users-me-opcode");
  });
  test("ignores slash direction, a trailing slash and case", () => {
    expect(projectIdForPath("c:/users/me/desktop/my-app/", index)).toBe("C--Users-me-Desktop-my-app");
  });
  test("no match or no path gives undefined", () => {
    expect(projectIdForPath("C:\\Users\\me\\other", index)).toBeUndefined();
    expect(projectIdForPath(undefined, index)).toBeUndefined();
    expect(projectIdForPath("", index)).toBeUndefined();
  });
});
