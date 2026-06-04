import { test, expect, type Page, type ConsoleMessage } from "@playwright/test";

const BASE = "http://localhost:5173/#/work";
const API = "http://127.0.0.1:47474/api/work";

const SUFFIX = String(Date.now());
const PROJECT_NAME = `Playwright Work Test ${SUFFIX}`;
const PROJECT_KEY = "PWT";
const PROJECT_DESC = "UI E2E project created by Playwright";

const TASK_TITLE = `Verify Work UI task ${SUFFIX}`;
const DOC_TITLE = `Playwright Spec ${SUFFIX}`;
const COMMENT_BODY = `Playwright comment ${SUFFIX}`;
const LINK_URI = `https://example.com/playwright-work-test/${SUFFIX}`;
const ATT_NAME = `playwright-note-${SUFFIX}.txt`;

const OVERVIEW_CONTENT = `# Playwright Overview ${SUFFIX}\n\nThis overview was edited through the UI.`;

// ── Helpers ──────────────────────────────────────────────────────────────────

async function waitForDataLoad(page: Page) {
  await page
    .locator("text=Loading…")
    .waitFor({ state: "detached", timeout: 15000 })
    .catch(() => {});
  await page.waitForTimeout(500);
}

async function selectProject(page: Page, name: string) {
  const selector = page.locator("[data-testid='work-project-selector']");
  await selector.waitFor({ timeout: 10000 });
  await page.waitForFunction(
    (sel) => {
      const el = document.querySelector(sel);
      return el && el.querySelectorAll("option:not([disabled])").length > 0;
    },
    "[data-testid='work-project-selector']",
    { timeout: 10000 },
  );
  const options = await selector.locator("option:not([disabled])").all();
  for (const opt of options) {
    const text = (await opt.textContent())?.trim() ?? "";
    if (text.endsWith(name)) {
      const val = await opt.getAttribute("value");
      if (val) {
        await selector.selectOption(val);
        // Wait for React to process the selection
        await page.waitForFunction(
          ([sel, expected]) => {
            const el = document.querySelector(sel) as HTMLSelectElement;
            return el?.value === expected;
          },
          ["[data-testid='work-project-selector']", val],
          { timeout: 5000 },
        );
        await waitForDataLoad(page);
        return true;
      }
    }
  }
  return false;
}

// ── Comprehensive E2E test ───────────────────────────────────────────────────

test.describe.serial("Work UI E2E", () => {
  let pageErrors: Error[] = [];
  let consoleErrors: string[] = [];
  let failedRequests: { url: string; status: number }[] = [];

  test.beforeEach(async ({ page }) => {
    pageErrors = [];
    consoleErrors = [];
    failedRequests = [];

    page.on("pageerror", (err) => {
      pageErrors.push(err);
    });

    page.on("console", (msg: ConsoleMessage) => {
      if (msg.type() === "error") {
        consoleErrors.push(msg.text());
      }
    });

    page.on("response", (res) => {
      if (res.url().includes("/api/work") && res.status() >= 400) {
        if (res.status() === 404 && res.url().includes("nonexistent")) return;
        failedRequests.push({ url: res.url(), status: res.status() });
      }
    });
  });

  test.afterEach(async ({}, testInfo) => {
    if (testInfo.status !== "passed" && testInfo.status !== "skipped") {
      // Screenshot on failure is handled by Playwright config
    }
    if (pageErrors.length > 0) {
      throw new Error(
        `Page errors: ${pageErrors.map((e) => e.message).join("; ")}`,
      );
    }
    const realConsoleErrors = consoleErrors.filter(
      (m) =>
        !m.includes("favicon") &&
        !m.includes("Download the React DevTools") &&
        !m.includes("[HMR]"),
    );
    if (realConsoleErrors.length > 0) {
      throw new Error(`Console errors: ${realConsoleErrors.join("; ")}`);
    }
    if (failedRequests.length > 0) {
      throw new Error(
        `Failed API requests: ${failedRequests.map((r) => `${r.status} ${r.url}`).join("; ")}`,
      );
    }
  });

  test("Full Work UI E2E flow", async ({ page }) => {
    // ── Cleanup: delete all stale projects from previous runs ──────────────
    try {
      const res = await page.request.get(`${API}/projects?limit=200`);
      const data = await res.json();
      for (const p of data.items ?? []) {
        await page.request.delete(`${API}/projects/${p.id}`);
      }
    } catch (_) { /* ignore cleanup errors */ }

    // ── Step 1: Navigate and verify page elements ─────────────────────────
    await page.goto(BASE);
    await page
      .getByRole("heading", { name: "Work", exact: true })
      .waitFor({ timeout: 15000 });

    await expect(
      page.getByRole("heading", { name: "Work", exact: true }),
    ).toBeVisible();
    await expect(
      page.locator("[data-testid='work-project-selector']"),
    ).toBeVisible();
    await expect(page.locator("[data-testid='btn-new-project']")).toBeVisible();
    await expect(page.locator("[data-testid='btn-new-task']")).toBeVisible();
    await expect(page.locator("[data-testid='btn-refresh']")).toBeVisible();
    await expect(page.locator("[data-testid='tab-overview']")).toBeVisible();
    await expect(page.locator("[data-testid='tab-board']")).toBeVisible();
    await expect(page.locator("[data-testid='tab-docs']")).toBeVisible();
    await expect(page.locator("[data-testid='tab-activity']")).toBeVisible();

    // ── Step 2: Create project ────────────────────────────────────────────
    await page.click("[data-testid='btn-new-project']");
    await page.waitForSelector("[data-testid='new-project-modal']", {
      timeout: 5000,
    });

    await page.fill("[data-testid='input-project-name']", PROJECT_NAME);
    await page.fill("[data-testid='input-project-key']", PROJECT_KEY);
    await page
      .locator("[data-testid='new-project-modal'] textarea")
      .first()
      .fill(PROJECT_DESC);

    await page.click("[data-testid='btn-create-project']");
    await page.waitForSelector("[data-testid='new-project-modal']", {
      state: "detached",
      timeout: 15000,
    });

    await waitForDataLoad(page);
    const selectedVal = await page
      .locator("[data-testid='work-project-selector']")
      .inputValue();
    expect(selectedVal).toBeTruthy();

    await expect(
      page.getByRole("heading", { name: PROJECT_NAME }),
    ).toBeVisible({ timeout: 5000 });

    // ── Step 3: Overview tab — edit and persist ───────────────────────────
    await page.click("[data-testid='tab-overview']");
    await waitForDataLoad(page);

    await expect(page.getByText("Total tasks", { exact: true })).toBeVisible({
      timeout: 5000,
    });

    const overviewArea = page.locator("[data-testid='overview-textarea']");
    await expect(overviewArea).toBeVisible({ timeout: 5000 });
    await overviewArea.fill(OVERVIEW_CONTENT);

    const saveBtn = page.locator("[data-testid='btn-save-overview']");
    await expect(saveBtn).toBeEnabled({ timeout: 3000 });
    await saveBtn.click();
    await page.waitForTimeout(2000);

    // Reload and verify persistence
    await page.reload();
    await page
      .getByRole("heading", { name: "Work", exact: true })
      .waitFor({ timeout: 15000 });
    await selectProject(page, PROJECT_NAME);
    await page.click("[data-testid='tab-overview']");
    await waitForDataLoad(page);

    const refreshed = page.locator("[data-testid='overview-textarea']");
    await expect(refreshed).toBeVisible({ timeout: 5000 });
    await expect(refreshed).toHaveValue(OVERVIEW_CONTENT, { timeout: 10000 });

    // ── Step 4: Task create, verify board, edit, persist ──────────────────
    await expect(page.locator("[data-testid='btn-new-task']")).toBeEnabled({
      timeout: 10000,
    });
    await page.click("[data-testid='btn-new-task']");
    await page.waitForSelector("[data-testid='task-drawer']", {
      timeout: 10000,
    });

    await page.fill("[data-testid='input-task-title']", TASK_TITLE);
    await page.fill(
      "[data-testid='input-task-description']",
      "Created by Playwright to validate task drawer",
    );
    await page.selectOption("[data-testid='select-task-status']", "todo");
    await page.selectOption("[data-testid='select-task-priority']", "high");
    await page.fill("[data-testid='input-task-labels']", "ui,e2e,playwright");
    await page.fill("[data-testid='input-task-assignee']", "playwright-agent");
    await page.fill(
      "[data-testid='input-task-acceptance']",
      "Task can be created\nTask can be moved\nComments links attachments work",
    );

    await page.click("[data-testid='btn-save-task']");
    await page.waitForSelector("[data-testid='task-drawer']", {
      state: "detached",
      timeout: 10000,
    });
    await waitForDataLoad(page);

    // Verify on board
    await page.click("[data-testid='tab-board']");
    await waitForDataLoad(page);
    const todoCol = page.locator("[data-testid='board-column-todo']");
    await expect(todoCol).toBeVisible({ timeout: 5000 });
    await expect(todoCol.locator(`text=${TASK_TITLE}`)).toBeVisible({
      timeout: 5000,
    });

    // Open task from board, edit status and priority
    const taskCard = todoCol
      .locator("button[data-testid^='task-card-']")
      .first();
    await taskCard.click();
    await page.waitForSelector("[data-testid='task-drawer']", {
      timeout: 5000,
    });

    await expect(page.locator("[data-testid='input-task-title']")).toHaveValue(
      TASK_TITLE,
    );
    await expect(
      page.locator("[data-testid='input-task-description']"),
    ).toHaveValue("Created by Playwright to validate task drawer");
    await expect(
      page.locator("[data-testid='input-task-assignee']"),
    ).toHaveValue("playwright-agent");

    await page.selectOption(
      "[data-testid='select-task-status']",
      "in_progress",
    );
    await page.selectOption("[data-testid='select-task-priority']", "urgent");

    await page.click("[data-testid='btn-save-task']");
    await page.waitForSelector("[data-testid='task-drawer']", {
      state: "detached",
      timeout: 10000,
    });
    await waitForDataLoad(page);

    // Verify task moved to in_progress
    await page.click("[data-testid='tab-board']");
    await waitForDataLoad(page);
    const inProgressCol = page.locator(
      "[data-testid='board-column-in_progress']",
    );
    await expect(inProgressCol.locator(`text=${TASK_TITLE}`)).toBeVisible({
      timeout: 5000,
    });

    // Reload and verify persistence
    await page.reload();
    await page
      .getByRole("heading", { name: "Work", exact: true })
      .waitFor({ timeout: 15000 });
    await selectProject(page, PROJECT_NAME);
    await page.click("[data-testid='tab-board']");
    await waitForDataLoad(page);
    const inProgAfter = page.locator(
      "[data-testid='board-column-in_progress']",
    );
    await expect(inProgAfter.locator(`text=${TASK_TITLE}`)).toBeVisible({
      timeout: 5000,
    });

    // Open and verify priority persisted
    const refreshedCard = inProgAfter
      .locator("button[data-testid^='task-card-']")
      .first();
    await refreshedCard.click();
    await page.waitForSelector("[data-testid='task-drawer']", {
      timeout: 5000,
    });
    await expect(
      page.locator("[data-testid='select-task-priority']"),
    ).toHaveValue("urgent");

    // ── Step 5: Task drawer tabs — comments, links, attachments, activity ─
    await page.click("[data-testid='drawer-tab-comments']");
    await page.waitForTimeout(1000);
    await page.fill("[data-testid='input-comment']", COMMENT_BODY);
    await page.click("[data-testid='btn-add-comment']");
    await page.waitForTimeout(2000);
    await expect(page.locator(`text=${COMMENT_BODY}`)).toBeVisible({
      timeout: 5000,
    });

    await page.click("[data-testid='drawer-tab-links']");
    await page.waitForTimeout(1000);
    await page.fill("[data-testid='input-link-uri']", LINK_URI);
    await page.fill("[data-testid='input-link-relation']", "references");
    await page.click("[data-testid='btn-add-link']");
    await page.waitForTimeout(2000);
    await expect(page.locator(`text=references`).first()).toBeVisible({
      timeout: 5000,
    });

    await page.click("[data-testid='drawer-tab-attachments']");
    await page.waitForTimeout(1000);
    await page.fill("[data-testid='input-att-name']", ATT_NAME);
    await page.fill("[data-testid='input-att-content-type']", "text/plain");
    await page.fill("[data-testid='input-att-uri']", `file://${ATT_NAME}`);
    await page.click("[data-testid='btn-add-attachment']");
    await page.waitForTimeout(2000);
    await expect(page.locator(`text=${ATT_NAME}`).first()).toBeVisible({
      timeout: 5000,
    });

    await page.click("[data-testid='drawer-tab-activity']");
    await page.waitForTimeout(1000);
    await expect(
      page.locator(
        "[data-testid='task-drawer'] [data-testid='drawer-tab-activity']",
      ),
    ).toBeVisible();

    await page.click("[data-testid='btn-cancel-task']");
    await page.waitForSelector("[data-testid='task-drawer']", {
      state: "detached",
    });

    // ── Step 6: Docs tab — create, edit, persist ─────────────────────────
    await page.click("[data-testid='tab-docs']");
    await waitForDataLoad(page);
    await expect(page.locator("[data-testid='docs-tab']")).toBeVisible({
      timeout: 5000,
    });

    await page.click("[data-testid='btn-new-doc']");
    await page.waitForTimeout(1000);

    const titleInput = page.locator("[data-testid='input-doc-title']");
    await expect(titleInput).toBeVisible({ timeout: 5000 });
    await titleInput.fill(DOC_TITLE);

    const bodyInput = page.locator("[data-testid='input-doc-body']");
    await bodyInput.fill(`# Playwright Spec ${SUFFIX}\n\nUI doc body.`);

    await page.click("[data-testid='btn-save-doc']");
    await page.waitForTimeout(2000);

    await expect(page.locator(`text=${DOC_TITLE}`).first()).toBeVisible({
      timeout: 5000,
    });

    await bodyInput.fill(
      `# Playwright Spec ${SUFFIX}\n\nUI doc body.\n\nUpdated through UI.`,
    );
    await page.click("[data-testid='btn-save-doc']");
    await page.waitForTimeout(2000);

    // Reload and verify persistence
    await page.reload();
    await page
      .getByRole("heading", { name: "Work", exact: true })
      .waitFor({ timeout: 15000 });
    await selectProject(page, PROJECT_NAME);
    await page.click("[data-testid='tab-docs']");
    await waitForDataLoad(page);

    const docList = page.locator(
      "[data-testid='docs-tab'] ul, [data-testid='docs-tab'] .divide-y",
    );
    await docList.locator(`text=${DOC_TITLE}`).first().click();
    await page.waitForTimeout(1000);

    const refreshedBody = page.locator("[data-testid='input-doc-body']");
    await expect(refreshedBody).toContainText("Updated through UI.", {
      timeout: 5000,
    });

    // ── Step 7: Activity tab — events present ────────────────────────────
    await page.click("[data-testid='tab-activity']");
    await waitForDataLoad(page);
    await expect(page.locator("[data-testid='activity-tab']")).toBeVisible({
      timeout: 5000,
    });

    const activityList = page.locator("[data-testid='activity-tab'] ul");
    await expect(activityList).toBeVisible({ timeout: 5000 });

    const actItems = activityList.locator("li");
    const actCount = await actItems.count();
    expect(actCount).toBeGreaterThanOrEqual(3);

    const firstActText = await actItems.first().textContent();
    expect(firstActText?.trim().length).toBeGreaterThan(0);

    // ── Step 8: Search — finds task and doc by suffix ─────────────────────
    await page.fill("[data-testid='search-input']", SUFFIX);
    await page.click("[data-testid='btn-search']");
    await page.waitForTimeout(3000);

    await expect(page.locator("text=Search results")).toBeVisible({
      timeout: 5000,
    });

    const resultItems = page.locator("ul li").filter({
      has: page.locator(`text=${SUFFIX}`),
    });
    await expect(resultItems.first()).toBeVisible({ timeout: 5000 });

    // Clear search
    await page.locator("button", { hasText: "Clear" }).click();
    await page.waitForTimeout(500);

    // ── Step 9: SSE live refresh — REST update reflected without reload ───
    await page.click("[data-testid='tab-board']");
    await waitForDataLoad(page);

    await expect(inProgressCol.locator(`text=${TASK_TITLE}`)).toBeVisible({
      timeout: 5000,
    });

    const projectId = await page
      .locator("[data-testid='work-project-selector']")
      .inputValue();
    expect(projectId).toBeTruthy();

    const tasksRes = await page.evaluate(
      async ({ api, pid }) => {
        const res = await fetch(`${api}/projects/${pid}/tasks?limit=200`);
        return res.json();
      },
      { api: API, pid: projectId },
    );
    const task = (tasksRes.items ?? []).find(
      (t: { title: string }) => t.title === TASK_TITLE,
    );
    expect(task).toBeTruthy();

    // Move to blocked via REST
    await page.evaluate(
      async ({ api, tid }) => {
        await fetch(`${api}/tasks/${tid}/move`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            item: { status: "blocked" },
            actor: { kind: "test", id: "sse-test", source_surface: "test" },
          }),
        });
      },
      { api: API, tid: task.id },
    );

    const blockedCol = page.locator("[data-testid='board-column-blocked']");
    await expect(blockedCol.locator(`text=${TASK_TITLE}`)).toBeVisible({
      timeout: 10000,
    });
    await expect(
      inProgressCol.locator(`text=${TASK_TITLE}`),
    ).not.toBeVisible({ timeout: 5000 });

    // Move back for cleanup
    await page.evaluate(
      async ({ api, tid }) => {
        await fetch(`${api}/tasks/${tid}/move`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            item: { status: "in_progress" },
            actor: { kind: "test", id: "sse-test", source_surface: "test" },
          }),
        });
      },
      { api: API, tid: task.id },
    );
    await expect(
      inProgressCol.locator(`text=${TASK_TITLE}`),
    ).toBeVisible({ timeout: 10000 });

    // ── Step 10: Overview tab — stats and description ─────────────────────
    await page.click("[data-testid='tab-overview']");
    await waitForDataLoad(page);

    // Use exact match for stat labels to avoid matching activity items
    await expect(page.getByText("Total tasks", { exact: true })).toBeVisible({
      timeout: 5000,
    });
    await expect(page.getByText("In progress", { exact: true })).toBeVisible();
    await expect(page.getByText("Blocked", { exact: true })).toBeVisible();
    await expect(page.getByText("Done", { exact: true })).toBeVisible();

    await expect(
      page.getByText(PROJECT_DESC).first(),
    ).toBeVisible({ timeout: 5000 });

    await expect(page.locator("text=Recent tasks")).toBeVisible();
    await expect(page.locator("text=Recent docs")).toBeVisible();
    await expect(page.locator("text=Recent activity")).toBeVisible();
  });
});
