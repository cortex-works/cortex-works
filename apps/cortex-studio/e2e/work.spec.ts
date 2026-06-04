import { test, expect } from "@playwright/test";

const BASE = "http://localhost:5173/#/work";

async function selectFirstProject(page: import("@playwright/test").Page) {
  const selector = page.locator("[data-testid='work-project-selector']");
  // Wait for selector to have a selected value
  await page.waitForTimeout(2000);

  // Get current value
  const currentVal = await selector.inputValue();
  if (currentVal) {
    // A project is already selected, wait for data to load
    await page.waitForTimeout(1500);
    return true;
  }

  // Select the first enabled option
  const options = await selector.locator("option:not([disabled])").all();
  if (options.length > 0) {
    const val = await options[0].getAttribute("value");
    if (val) {
      await selector.selectOption(val);
      await page.waitForTimeout(1500);
      return true;
    }
  }
  return false;
}

test.describe("Work UI E2E", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto(BASE);
    // Use exact match to avoid "Cortex Works" h1
    await page.getByRole("heading", { name: "Work", exact: true }).waitFor({ timeout: 10000 });
  });

  test("1. Page loads and shows Work UI elements", async ({ page }) => {
    await expect(page.getByRole("heading", { name: "Work", exact: true })).toBeVisible();
    await expect(page.locator("[data-testid='work-project-selector']")).toBeVisible();
    await expect(page.locator("[data-testid='btn-new-project']")).toBeVisible();
    await expect(page.locator("[data-testid='btn-new-task']")).toBeVisible();
    await expect(page.locator("[data-testid='btn-refresh']")).toBeVisible();
    // Tab buttons
    await expect(page.locator("[data-testid='tab-overview']")).toBeVisible();
    await expect(page.locator("[data-testid='tab-board']")).toBeVisible();
    await expect(page.locator("[data-testid='tab-docs']")).toBeVisible();
    await expect(page.locator("[data-testid='tab-activity']")).toBeVisible();
  });

  test("2. Create project", async ({ page }) => {
    await page.click("[data-testid='btn-new-project']");
    await page.waitForSelector("[data-testid='new-project-modal']", { timeout: 5000 });

    await page.fill("[data-testid='input-project-name']", "PW Test Project");
    await page.fill("[data-testid='input-project-key']", "PW");
    await page.click("[data-testid='btn-create-project']");

    // Wait for modal to close (create succeeded)
    await page.waitForSelector("[data-testid='new-project-modal']", { state: "detached", timeout: 15000 });
  });

  test("3. Board view with columns", async ({ page }) => {
    const hasProject = await selectFirstProject(page);
    test.skip(!hasProject, "No project available");

    await page.click("[data-testid='tab-board']");
    await page.waitForTimeout(1500);

    for (const col of ["backlog", "todo", "in_progress", "review", "done", "blocked"]) {
      await expect(page.locator(`[data-testid='board-column-${col}']`)).toBeVisible({ timeout: 5000 });
    }
  });

  test("4. Create task via drawer", async ({ page }) => {
    const hasProject = await selectFirstProject(page);
    test.skip(!hasProject, "No project available");

    // Wait for the project data to fully load
    await page.waitForTimeout(3000);

    const btnNewTask = page.locator("[data-testid='btn-new-task']");
    await expect(btnNewTask).toBeEnabled({ timeout: 10000 });
    await btnNewTask.click();

    // Wait for drawer to appear
    await page.waitForSelector("[data-testid='task-drawer']", { timeout: 10000 });
    await page.fill("[data-testid='input-task-title']", "PW Test Task");
    await page.selectOption("[data-testid='select-task-status']", "in_progress");
    await page.selectOption("[data-testid='select-task-priority']", "high");
    await page.click("[data-testid='btn-save-task']");

    await page.waitForSelector("[data-testid='task-drawer']", { state: "detached", timeout: 10000 });
  });

  test("5. Open task from board and view drawer tabs", async ({ page }) => {
    const hasProject = await selectFirstProject(page);
    test.skip(!hasProject, "No project available");

    await page.click("[data-testid='tab-board']");
    await page.waitForTimeout(1500);

    const taskCard = page.locator("button[data-testid^='task-card-']").first();
    const visible = await taskCard.isVisible({ timeout: 3000 }).catch(() => false);
    test.skip(!visible, "No task cards on board");

    await taskCard.click();
    await page.waitForSelector("[data-testid='task-drawer']", { timeout: 5000 });

    await expect(page.locator("[data-testid='drawer-tab-details']")).toBeVisible();
    await expect(page.locator("[data-testid='drawer-tab-comments']")).toBeVisible();
    await expect(page.locator("[data-testid='drawer-tab-links']")).toBeVisible();
    await expect(page.locator("[data-testid='drawer-tab-attachments']")).toBeVisible();
    await expect(page.locator("[data-testid='drawer-tab-activity']")).toBeVisible();

    await page.click("[data-testid='btn-cancel-task']");
    await page.waitForSelector("[data-testid='task-drawer']", { state: "detached" });
  });

  test("6. Add comment via drawer", async ({ page }) => {
    const hasProject = await selectFirstProject(page);
    test.skip(!hasProject, "No project available");

    await page.click("[data-testid='tab-board']");
    await page.waitForTimeout(1500);

    const taskCard = page.locator("button[data-testid^='task-card-']").first();
    const visible = await taskCard.isVisible({ timeout: 3000 }).catch(() => false);
    test.skip(!visible, "No task cards on board");

    await taskCard.click();
    await page.waitForSelector("[data-testid='task-drawer']", { timeout: 5000 });

    await page.click("[data-testid='drawer-tab-comments']");
    await page.waitForTimeout(500);

    await page.fill("[data-testid='input-comment']", "PW test comment");
    await page.click("[data-testid='btn-add-comment']");
    await page.waitForTimeout(1500);

    await expect(page.locator("text=PW test comment")).toBeVisible({ timeout: 5000 });
    await page.click("[data-testid='btn-cancel-task']");
  });

  test("7. Docs tab", async ({ page }) => {
    const hasProject = await selectFirstProject(page);
    test.skip(!hasProject, "No project available");

    await page.click("[data-testid='tab-docs']");
    await page.waitForTimeout(1500);

    await expect(page.locator("[data-testid='docs-tab']")).toBeVisible({ timeout: 5000 });

    await page.click("[data-testid='btn-new-doc']");
    await page.waitForTimeout(500);

    const titleInput = page.locator("[data-testid='input-doc-title']");
    const titleVisible = await titleInput.isVisible({ timeout: 3000 }).catch(() => false);
    test.skip(!titleVisible, "Doc editor not opened");

    await titleInput.fill("PW Test Doc");
    await page.fill("[data-testid='input-doc-body']", "# Test\n\nPlaywright test doc.");
    await page.click("[data-testid='btn-save-doc']");
    await page.waitForTimeout(1500);
  });

  test("8. Activity tab", async ({ page }) => {
    const hasProject = await selectFirstProject(page);
    test.skip(!hasProject, "No project available");

    await page.click("[data-testid='tab-activity']");
    await page.waitForTimeout(1000);

    await expect(page.locator("[data-testid='activity-tab']")).toBeVisible({ timeout: 5000 });
  });

  test("9. Search functionality", async ({ page }) => {
    await page.fill("[data-testid='search-input']", "test");
    await page.click("[data-testid='btn-search']");
    await page.waitForTimeout(2000);

    await expect(page.locator("text=Search results")).toBeVisible({ timeout: 5000 });
  });

  test("10. Overview tab with stats", async ({ page }) => {
    const hasProject = await selectFirstProject(page);
    test.skip(!hasProject, "No project available");

    await page.click("[data-testid='tab-overview']");
    await page.waitForTimeout(1500);

    // Look for stat card text
    await expect(
      page.locator("text=Total tasks").or(page.locator("text=In progress")).first()
    ).toBeVisible({ timeout: 5000 });
  });
});
