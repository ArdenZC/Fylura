import brandIcon from "../../../build/icon.png";
import { cn } from "../../utils/tw";

type BrandMarkSize = "micro" | "sidebar" | "app";

type BrandMarkProps = {
  size?: BrandMarkSize;
  decorative?: boolean;
  className?: string;
  "aria-label"?: string;
};

const sizeClasses: Record<BrandMarkSize, { root: string; radius: string }> = {
  micro: { root: "h-5 w-5", radius: "rounded-[5.5px]" },
  sidebar: { root: "h-[30px] w-[30px]", radius: "rounded-[8px]" },
  app: { root: "h-20 w-20", radius: "rounded-[18px]" }
};

/** The approved repository logo (build/icon.png) at UI sizes. */
export function BrandMark({
  size = "sidebar",
  decorative = false,
  className,
  "aria-label": ariaLabel = "Fylura"
}: BrandMarkProps) {
  const classes = sizeClasses[size];

  return (
    <span
      className={cn("relative inline-block shrink-0 overflow-hidden", classes.root, className)}
      role={decorative ? undefined : "img"}
      aria-hidden={decorative || undefined}
      aria-label={decorative ? undefined : ariaLabel}
      data-brand-mark-size={size}
    >
      <img
        src={brandIcon}
        alt=""
        className={cn("block h-full w-full object-cover", classes.radius)}
        draggable={false}
      />
    </span>
  );
}
