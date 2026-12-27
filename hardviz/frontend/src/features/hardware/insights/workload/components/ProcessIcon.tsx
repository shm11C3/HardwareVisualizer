import { AppWindowIcon } from "@phosphor-icons/react";

/**
 * An application's own icon, or a generic one when none is known. Always
 * shown beside the application's name, so it is hidden from screen readers.
 */
export const ProcessIcon = ({
  src,
  size,
}: {
  src: string | undefined;
  size: number;
}) =>
  src == null ? (
    <AppWindowIcon
      className="shrink-0 text-muted-foreground"
      size={size}
      aria-hidden="true"
      data-testid="process-icon-generic"
    />
  ) : (
    <img
      className="shrink-0"
      src={src}
      width={size}
      height={size}
      alt=""
      data-testid="process-icon"
    />
  );
