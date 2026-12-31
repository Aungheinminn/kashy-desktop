/** Uses the installed app the way a person would, on data of its own, and takes screenshots along the way. */
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, renameSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as wait } from "node:timers/promises";
import { chromium } from "playwright-core";
import { startServer, startUpdates } from "./server.mjs";

const exe = process.env.KASHY_EXE;
assert(exe, "KASHY_EXE must point at the installed app");
const out = join(import.meta.dirname, "out");
mkdirSync(out, { recursive: true });
let data = mkdtempSync(join(tmpdir(), "kashy-"));
/** Opened by the policy that windows.yml sets. */
const PORT = 9333;
const server = await startServer();
const updates = await startUpdates(process.env.TEST_CERTIFICATE, process.env.KASHY_NEXT_SETUP);

/** What the desktop and the app's processes look like, for when its window can't be reached. */
function diagnose(app, stderr) {
  const file = join(out, "desktop.png");
  const { stdout } = spawnSync("pwsh", ["-NoProfile", "-Command", `
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = [System.Drawing.Bitmap]::new($b.Width, $b.Height)
    [System.Drawing.Graphics]::FromImage($image).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $image.Save('${file}')
    Get-CimInstance Win32_Process | Where-Object Name -match 'kashy' | Format-List Name, ProcessId, CommandLine
    Get-NetTCPConnection -LocalPort ${PORT} -ErrorAction SilentlyContinue | Format-Table LocalAddress, State, OwningProcess
    Get-WinEvent -FilterHashtable @{ LogName = 'Application'; StartTime = (Get-Date).AddMinutes(-5) } -ErrorAction SilentlyContinue | Where-Object Message -match 'kashy' | Format-List Message
  `], { encoding: "utf8" });
  console.error("exit code:", app?.exitCode, "\nstderr:", stderr, "\n", stdout);
}

async function launch() {
  const app = spawnApp();
  return { app, ...(await connect(app)) };
}

function spawnApp(...args) {
  const app = spawn(exe, args, {
    env: {
      ...process.env, KASHY_TEST_SERVER: server.url, KASHY_TEST_UPDATES: updates.url,
      ...(data && { KASHY_DATA_DIR: data, WEBVIEW2_USER_DATA_FOLDER: join(data, "webview") }),
    },
  });
  return app;
}

/** Reaches the window of the app that is running, whoever started it. */
async function connect(app) {
  let stderr = "";
  app?.stderr.on("data", (d) => { stderr += d; });
  let refused;
  const exited = new Promise((resolve) => app?.once("exit", resolve));
  let browser;
  for (let tries = 0; !browser; tries++) {
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${PORT}`).catch((e) => { refused = e; return null; });
    if (!browser && (tries >= 120 || (app && app.exitCode !== null))) {
      diagnose(app, stderr);
      throw new Error("the app's window never came up", { cause: refused });
    }
    if (!browser) await wait(500);
  }
  const context = browser.contexts()[0];
  const page = context.pages()[0] ?? await context.waitForEvent("page", { timeout: 30_000 });
  page.setDefaultTimeout(10_000);
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  page.on("console", (m) => { if (m.type() === "error") errors.push(m.text()); });
  await page.locator(".home").waitFor();
  return { browser, page, errors, exited };
}

async function quit({ page, exited, browser, errors }) {
  await page.getByRole("button", { name: "Close", exact: true }).click().catch(() => {});
  assert.equal(await Promise.race([exited, wait(15_000, "still running")]), 0, "closing the window quits");
  await browser.close().catch(() => {});
  assert.deepEqual(errors, [], "no errors in the window");
}

let shots = 0;
const shot = (page, name) => page.screenshot({ path: join(out, `${String(++shots).padStart(2, "0")}-${name}.png`) });
const check = (what) => console.log("ok ", what);
const balance = (page) => page.locator(".big").innerText().then((t) => t.replace(/\s+/g, " "));
async function until(what, ask) {
  for (let tries = 0; tries < 100; tries++) {
    if (await ask()) return;
    await wait(100);
  }
  assert.fail(what);
}

async function add(page, amount, note, type = "Cash out") {
  await page.keyboard.press("Control+n");
  await page.locator("#amount").fill(amount);
  await page.getByRole("dialog").getByRole("button", { name: type }).click();
  await page.locator("#note").fill(note);
  await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
  await page.locator(".day").getByText(note).waitFor();
}

async function everyday() {
  let app = await launch();
  let { page } = app;
  await add(page, "200000", "From bank", "Cash in");
  await add(page, "12,500", "မုန့်ဟင်းခါး");
  assert.equal(await balance(page), "187,500 MMK");
  await page.locator(".day").getByText("မုန့်ဟင်းခါး").click();
  await page.locator("#amount").fill("13000");
  await page.keyboard.press("Enter");
  await page.locator(".day").getByText("−13,000 MMK").waitFor();
  await shot(page, "home");

  await page.getByRole("button", { name: "Hide amounts" }).click();
  await page.getByRole("button", { name: "Show amounts" }).waitFor();
  assert.equal(await balance(page), "******");
  assert.deepEqual(await page.locator(".tot b").allInnerTexts(), ["******", "******"]);
  await shot(page, "amounts-hidden");
  await quit(app);

  app = await launch();
  ({ page } = app);
  assert.equal(await balance(page), "******", "still hidden after closing");
  await page.getByRole("button", { name: "Show amounts" }).click();
  await page.getByRole("button", { name: "Hide amounts" }).waitFor();
  assert.equal(await balance(page), "187,000 MMK");
  await page.getByRole("button", { name: "Cash out", exact: true }).first().click();
  assert.equal(await balance(page), "13,000 MMK", "red says it is negative, without a minus");
  assert(await page.locator(".big.ex").isVisible());
  await shot(page, "negative");
  await page.getByRole("button", { name: "All", exact: true }).click();
  check("hiding the amounts, and a negative total without a minus");
  await page.locator(".day").getByText("မုန့်ဟင်းခါး").click();
  await page.getByText("12,500 MMK").waitFor();
  await shot(page, "edit");
  await page.keyboard.press("Escape");
  check("entries and their earlier amounts are still there after closing");

  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: "Dark" }).click();
  await until("the window turns dark", () => page.evaluate(() => document.documentElement.dataset.theme === "dark"));
  await page.getByRole("button", { name: "မြန်မာ" }).click();
  await until("the texts turn Burmese", () => page.evaluate(() => document.documentElement.lang === "my"));
  await shot(page, "settings-burmese-dark");
  await page.getByRole("button", { name: "English" }).click();
  await page.getByRole("button", { name: "Light" }).click();
  check("theme and language");
  return app;
}

async function signInAndSync({ page }) {
  await page.getByRole("button", { name: "Sign in with Google", exact: true }).click();
  await page.getByText("mia@example.com", { exact: true }).waitFor({ timeout: 60_000 });
  await page.getByRole("button", { name: "Request access" }).click();
  await page.getByText("Waiting for approval").waitFor({ timeout: 60_000 });
  assert.equal(server.state.entries.size, 0, "nothing is sent before approval");
  server.state.access = "approved";
  await page.evaluate(() => dispatchEvent(new Event("focus")));
  await until("the entries reach the server", () => server.entry("From bank"));
  await page.getByText("Last synced").waitFor();
  await shot(page, "synced");

  const tea = server.entry("မုန့်ဟင်းခါး");
  assert.deepEqual([tea.amount, tea.amountHistory.length, tea.type], [1_300_000, 1, "OUT"]);
  server.change(tea, { uid: "from-the-phone", note: "Added on the phone", amount: 50_000, amountHistory: [] });
  await page.getByRole("button", { name: "Sync now" }).click();
  await page.getByRole("button", { name: "Back", exact: true }).click();
  await page.locator(".day").getByText("Added on the phone").waitFor();
  assert.equal(await balance(page), "186,500 MMK");
  check("signing in, asking for access and syncing both ways");

  // Closed straight after adding, the way a person would.
  await add(page, "700", "Added while closing");
}

let written = 0;
/** Leaves a payment the way Notenest does. */
function pay(name, amount) {
  const inbox = join(data, "inbox");
  mkdirSync(inbox, { recursive: true });
  const file = join(inbox, `${String(Date.now()).padStart(13, "0")}-${String(++written).padStart(4, "0")}-e2e`);
  const payment = { v: 1, op: "save", uid: `payment-${written}`, amount, name, noteUid: "trip", noteTitle: "Bagan trip", walletUid: "default", timestamp: Date.now(), at: Date.now() };
  writeFileSync(`${file}.tmp`, JSON.stringify(payment));
  renameSync(`${file}.tmp`, `${file}.json`);
}
const exitOf = (app) => new Promise((resolve) => app.once("exit", resolve));
const hasWindow = () => fetch(`http://127.0.0.1:${PORT}/json/version`).then(() => true, () => false);

async function paymentsFromNotenest() {
  let app = await launch();
  let { page } = app;
  pay("Hotel", 8_000_000);
  assert.equal(await exitOf(spawnApp("--inbox")), 0, "a second start hands over and quits");
  await page.locator(".day .row", { hasText: "Hotel" }).getByText("Bagan trip").waitFor();
  await page.locator(".day").getByText("Hotel").click();
  await page.getByText("From note: Bagan trip").waitFor();
  await shot(page, "from-a-note");
  await page.keyboard.press("Escape");
  await until("the payment reaches the server", () => server.entry("Hotel")?.noteTitle === "Bagan trip");
  await quit(app);
  check("a payment from Notenest shows up in the open window");

  pay("Bus", 4_000_000);
  const alone = spawnApp("--inbox");
  const gone = exitOf(alone);
  let seen = false;
  while (alone.exitCode === null && !seen) {
    seen = await hasWindow();
    await wait(100);
  }
  assert(!seen, "no window opens");
  assert.equal(await gone, 0);
  assert.equal(server.entry("Bus")?.noteUid, "trip");
  assert.deepEqual(readdirSync(join(data, "inbox")), []);
  check("without a window, a payment is saved and synced, and Kashy quits");

  server.state.syncTakes = 8_000;
  pay("Food", 1_500_000);
  const first = spawnApp("--inbox");
  await wait(3_000);
  assert.equal(first.exitCode, null, "still syncing");
  const started = exitOf(spawnApp());
  app = { app: first, ...(await connect(first)) };
  ({ page } = app);
  assert.equal(await started, 0);
  await page.locator(".day").getByText("Food").waitFor();
  server.state.syncTakes = 0;
  await wait(12_000);
  assert.equal(first.exitCode, null, "it stays open once the sync is done");
  await shot(page, "opened-during-an-inbox-run");
  await quit(app);
  check("starting Kashy during that opens its window and keeps it open");
}

async function backUpToDrive() {
  let app = await launch();
  let { page } = app;
  await page.getByRole("button", { name: "Settings", exact: true }).first().click();
  await page.getByRole("button", { name: "Back up now" }).click();
  await page.getByText("Backed up to Google Drive").waitFor({ timeout: 60_000 });
  await shot(page, "backed-up");
  assert(server.backup().entries.some((e) => e.note === "Added on the phone"));
  assert.match(server.sheet(), /Added on the phone/);

  await page.getByRole("button", { name: "Back", exact: true }).click();
  await add(page, "900", "After the backup");
  await page.getByRole("button", { name: "Settings", exact: true }).first().click();
  await page.getByRole("button", { name: "Restore from Drive" }).click();
  await page.getByRole("button", { name: "Replace" }).click();
  await page.getByText("This can't be undone").waitFor();
  await page.getByRole("button", { name: "Replace" }).click();
  await page.getByText("Replaced with the backup").waitFor();
  await page.getByRole("button", { name: "Back", exact: true }).click();
  await page.locator(".day").getByText("Added on the phone").waitFor();
  assert.equal(await page.locator(".day").getByText("After the backup").count(), 0);
  check("backing up to Drive and restoring");
  await quit(app);

  // Two days later.
  const db = new DatabaseSync(join(data, "kashy.db"));
  db.prepare("UPDATE settings SET value = ? WHERE key = 'lastBackupAt'").run(String(Date.now() - 2 * 86_400_000));
  db.close();
  app = await launch();
  ({ page } = app);
  await add(page, "300", "For the automatic backup");
  for (let waited = 0; !server.backup().entries.some((e) => e.note === "For the automatic backup"); waited++) {
    assert(waited < 90, "the automatic backup never ran");
    await wait(1_000);
  }
  check("automatic backup");
  await quit(app);
}

/** Takes an update the way a person would, and finds everything still there in the new version. */
async function takeUpdate() {
  if (!process.env.KASHY_NEXT_SETUP) return console.log("skip the update: this run has no newer version to install");
  // Where a person's data is. The installer opens the new version without any of the test's settings.
  data = null;
  const { page, exited, browser } = await launch();
  await add(page, "500", "Written before the update");
  await page.getByRole("button", { name: "Settings", exact: true }).first().click();
  await page.getByRole("button", { name: "Check for updates" }).click();
  await page.getByText("You have the latest version.").waitFor();
  updates.release("99.0.0");
  await page.getByRole("button", { name: "Check for updates" }).click();
  await page.getByRole("button", { name: "Update to 99.0.0" }).click();
  await shot(page, "update-ready");
  await page.getByRole("button", { name: "Update now" }).click();
  if (await Promise.race([exited.then(() => false), wait(180_000, true)])) {
    await shot(page, "update-stuck");
    assert.fail("the app never closed to update");
  }
  await browser.close().catch(() => {});
  await wait(3_000);
  // The installer opens the new version by itself, with the same data.
  const next = await connect(null);
  await next.page.locator(".day").getByText("Written before the update").waitFor().catch(async (e) => { await shot(next.page, "after-the-update-failed"); throw e; });
  await next.page.getByRole("button", { name: "Settings", exact: true }).first().click();
  await next.page.getByText("99.0.0").waitFor();
  await shot(next.page, "after-the-update");
  await next.page.getByRole("button", { name: "Close", exact: true }).click().catch(() => {});
  await next.browser.close().catch(() => {});
  check("an update downloads, installs and opens again as the new version, with the entries still there");
}

const app = await everyday();
await signInAndSync(app);
await quit(app);
assert(server.entry("Added while closing"), "what was waiting is sent on the way out");
check("closing the window sends what was waiting");
await paymentsFromNotenest();
await backUpToDrive();
await takeUpdate();
process.exit(0);
