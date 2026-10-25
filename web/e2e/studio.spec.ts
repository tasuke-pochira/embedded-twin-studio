import { expect, test } from "@playwright/test";

test.beforeEach(async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  (page as unknown as { __errors: string[] }).__errors = errors;
});

test.afterEach(async ({ page }) => {
  expect((page as unknown as { __errors: string[] }).__errors).toEqual([]);
});

test("streams live telemetry and renders every view", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".chip", { hasText: "link" })).toContainText("live");
  await expect(page.locator(".chip", { hasText: "state" })).toContainText("Running");
  await expect(page.locator(".term pre")).toContainText("TwinBoard-F407 demo");
  // PWM LEDs animate on the PCB.
  await expect(page.locator(".duty b").first()).not.toHaveText("0%", { timeout: 10_000 });
  for (const tab of ["3D", "PCB", "Bus monitor", "Diagnostics", "Console", "CPU", "Power", "Registers", "Fault injection", "Scenarios", "Environment"]) {
    await page.getByRole("tab", { name: tab }).click();
  }
  await page.getByRole("tab", { name: "Registers" }).click();
  await page.locator(".periph-list button", { hasText: "TIM4" }).click();
  await expect(page.locator(".reg-row summary", { hasText: "CCER" }).locator(".val")).toHaveText("0x00001111");
});

test("console round-trip and fault injection reach the firmware", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".chip", { hasText: "link" })).toContainText("live");
  await page.getByRole("tab", { name: "Console" }).click();
  await page.fill('input[aria-label="Send to console"]', "s");
  await page.press('input[aria-label="Send to console"]', "Enter");
  await expect(page.locator(".term pre")).toContainText("status: lis3dsh=ok");

  await page.getByRole("tab", { name: "Fault injection" }).click();
  const card = page.locator(".fault-card", { hasText: "Device failure" });
  await card.locator("select").first().selectOption("U4");
  await card.getByRole("spinbutton", { name: "Duration (ms)" }).fill("1500");
  await card.getByRole("button", { name: "Inject" }).click();
  await expect(page.locator(".term pre")).toContainText("tmp102=ERR", { timeout: 10_000 });
  await expect(page.locator(".toast", { hasText: "U4" })).toBeVisible();
});

test("scenario runner reports a pass", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("tab", { name: "Scenarios" }).click();
  const sc = page.locator(".scenario", { hasText: "boot-smoke" });
  await sc.getByRole("button", { name: "Run" }).click();
  await expect(sc.locator(".verdict")).toHaveText(/PASS/, { timeout: 20_000 });
});

test("phone layout has no horizontal overflow @mobile", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".chip", { hasText: "link" })).toContainText("live");
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow).toBeLessThanOrEqual(0);
});
