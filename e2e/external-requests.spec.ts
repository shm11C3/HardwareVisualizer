import { expect, test } from "@playwright/test";
import { gotoApp, seedHardwareHistory } from "./helpers";

test("the interface loads without requests to other hosts", async ({
  baseURL,
  page,
}) => {
  const appHost = new URL(baseURL ?? "").host;
  const externalRequests: string[] = [];
  page.on("request", (request) => {
    const url = new URL(request.url());
    if (/^https?:$/.test(url.protocol) && url.host !== appHost) {
      externalRequests.push(request.url());
    }
  });

  await gotoApp(page);
  await seedHardwareHistory(page);

  expect(externalRequests).toEqual([]);
});
