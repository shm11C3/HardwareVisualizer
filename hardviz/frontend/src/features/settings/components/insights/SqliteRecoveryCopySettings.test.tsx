import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mockGet = vi.fn();
const mockRemove = vi.fn();
vi.mock("@/rspc/bindings", () => ({
  commands: {
    getSqliteRecoveryCopy: () => mockGet(),
    removeSqliteRecoveryCopy: () => mockRemove(),
  },
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) =>
      [key.split(".").at(-1), ...Object.values(options ?? {})].join(":"),
    i18n: { language: "en" },
  }),
}));

import { SqliteRecoveryCopySettings } from "./SqliteRecoveryCopySettings";

const ok = (data: unknown) => ({ status: "ok", data });
const copy = {
  sizeBytes: 1024 ** 3,
  lastModifiedMs: new Date(2026, 8, 13, 12).getTime(),
};

const openConfirmation = async () => {
  fireEvent.click(await screen.findByRole("button", { name: "remove" }));
  return screen.getByRole("alertdialog");
};

describe("SqliteRecoveryCopySettings", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mockGet.mockResolvedValue(ok(copy));
  });
  afterEach(cleanup);

  it("renders nothing without a copy", async () => {
    mockGet.mockResolvedValue(ok(null));
    const { container } = render(<SqliteRecoveryCopySettings />);
    await waitFor(() => expect(mockGet).toHaveBeenCalled());
    expect(container).toBeEmptyDOMElement();
  });

  it("shows the size and when the copy was last used", async () => {
    render(<SqliteRecoveryCopySettings />);
    expect(await screen.findByText("size:1 GB")).toBeInTheDocument();
    expect(screen.getByText("lastUsed:September 13, 2026")).toBeInTheDocument();
  });

  it("reports a failed read instead of hiding the entry, and retries", async () => {
    vi.spyOn(console, "error").mockImplementationOnce(() => {});
    mockGet.mockResolvedValueOnce({ status: "error", error: "denied" });
    render(<SqliteRecoveryCopySettings />);
    expect(await screen.findByTestId("load-failure")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "retry" }));
    expect(await screen.findByText("size:1 GB")).toBeInTheDocument();
    expect(screen.queryByTestId("load-failure")).not.toBeInTheDocument();
  });

  it("removes nothing until confirmed", async () => {
    render(<SqliteRecoveryCopySettings />);
    await openConfirmation();
    fireEvent.click(screen.getByRole("button", { name: "cancel" }));

    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(mockRemove).not.toHaveBeenCalled();
  });

  it("disappears once the copy is removed", async () => {
    mockRemove.mockResolvedValue(ok(null));
    const { container } = render(<SqliteRecoveryCopySettings />);
    await openConfirmation();
    fireEvent.click(screen.getByRole("button", { name: "confirm" }));

    await waitFor(() => expect(container).toBeEmptyDOMElement());
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(mockRemove).toHaveBeenCalledTimes(1);
  });

  it("stays, with the reason, when the removal is refused", async () => {
    mockRemove.mockResolvedValue({ status: "error", error: "file in use" });
    render(<SqliteRecoveryCopySettings />);
    await openConfirmation();
    fireEvent.click(screen.getByRole("button", { name: "confirm" }));

    expect(await screen.findByText("file in use")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "confirm" })).toBeEnabled();
    fireEvent.click(screen.getByRole("button", { name: "cancel" }));
    expect(screen.getByText("size:1 GB")).toBeInTheDocument();
  });
});
