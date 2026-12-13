import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { UploadImage } from "@/features/settings/components/UploadImage";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string) => key,
  }),
}));

vi.mock("@/hooks/appearance/useBgImage", () => ({
  useBackgroundImage: () => ({
    saveBackgroundImage: vi.fn(),
    failures: new Set(),
  }),
}));

if (!URL.createObjectURL) {
  URL.createObjectURL = () => "blob:testurl";
}
if (!URL.revokeObjectURL) {
  URL.revokeObjectURL = () => {};
}

const pickerFace = () =>
  screen
    .getByText("pages.settings.backgroundImage.upload.pleaseSelectAFile")
    .closest("label");

describe("UploadImage", () => {
  afterEach(() => {
    cleanup();
  });

  // #1709: with Transparent UI the visible control sat above an invisible
  // input and took every click. The visible control is now the input's own
  // label, so a click reaches the picker whatever is painted on top.
  it("renders the visible picker as a label for the file input", () => {
    const { container } = render(<UploadImage />);
    const input = container.querySelector('input[type="file"]');

    expect(input).not.toBeNull();
    expect(pickerFace()).not.toBeNull();
    expect(pickerFace()?.htmlFor).toBe(input?.id);
  });

  it("labels the file input with the field name", () => {
    render(<UploadImage />);

    expect(
      screen.getByLabelText("pages.settings.backgroundImage.upload.name"),
    ).toHaveAttribute("type", "file");
  });

  it("shows the chosen file's name after a file is picked through the visible control", async () => {
    const user = userEvent.setup();
    render(<UploadImage />);
    const face = pickerFace();
    if (!face) throw new Error("the picker face is not a label");

    await user.upload(
      face,
      new File(["png"], "wallpaper.png", { type: "image/png" }),
    );

    expect(await screen.findByText("wallpaper.png")).toBeInTheDocument();
  });
});
