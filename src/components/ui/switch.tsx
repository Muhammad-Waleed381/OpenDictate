import { cn } from "@/lib/utils"
import type { ButtonHTMLAttributes } from "react"

/**
 * On/off switch. On, the track fills violet and the thumb carries a small
 * check, so the state reads without relying on colour alone.
 */
function Switch({
  className,
  checked = false,
  onCheckedChange,
  size = "default",
  ...props
}: Omit<ButtonHTMLAttributes<HTMLButtonElement>, "onChange"> & {
  checked?: boolean
  onCheckedChange?: (checked: boolean) => void
  size?: "sm" | "default"
}) {
  const big = size === "default"
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      data-slot="switch"
      data-size={size}
      data-state={checked ? "on" : "off"}
      className={cn(
        "peer relative inline-flex shrink-0 cursor-pointer items-center rounded-full border-0 p-0.5 outline-none transition-[background-color,box-shadow] duration-200 ease-fluid after:absolute after:-inset-x-3 after:-inset-y-2 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-card disabled:cursor-not-allowed disabled:opacity-45",
        big ? "h-6 w-11" : "h-4 w-7",
        checked
          ? "bg-brand shadow-[inset_0_1px_2px_rgb(15_8_60/0.25)]"
          : "bg-input shadow-[inset_0_1px_2px_rgb(15_8_60/0.12)] hover:bg-foreground/25",
        className
      )}
      {...props}
      onClick={() => onCheckedChange?.(!checked)}
    >
      <span
        data-slot="switch-thumb"
        className={cn(
          "pointer-events-none flex items-center justify-center rounded-full bg-white shadow-[0_1px_2px_rgb(15_8_60/0.3),0_2px_6px_-1px_rgb(15_8_60/0.25)] transition-transform duration-200 ease-fluid motion-reduce:transition-none",
          big ? "size-5" : "size-3",
          checked && (big ? "translate-x-5" : "translate-x-3")
        )}
      >
        {big && (
          <svg
            viewBox="0 0 12 12"
            aria-hidden
            className={cn(
              "size-2.5 text-brand transition-[opacity,transform] duration-200 ease-fluid",
              checked ? "scale-100 opacity-100" : "scale-50 opacity-0"
            )}
          >
            <path d="M2.5 6.2 5 8.5l4.5-5" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        )}
      </span>
    </button>
  )
}

export { Switch }
