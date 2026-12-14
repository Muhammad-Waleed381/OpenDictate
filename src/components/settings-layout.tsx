import type { ReactNode } from "react";
import { Label } from "@/components/ui/label";
import { cn } from "@/lib/utils";

/**
 * A titled group of settings. The rows sit in one bordered list, separated by
 * hairlines, so related settings read as one block.
 */
export function SettingsSection({
  id,
  title,
  description,
  footer,
  children,
}: {
  id: string;
  title: string;
  description?: ReactNode;
  footer?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section aria-labelledby={`${id}-title`} className="flex flex-col gap-3">
      <div className="flex flex-col gap-0.5 px-1">
        <h2 id={`${id}-title`} className="font-wide text-base font-bold text-foreground">
          {title}
        </h2>
        {description && <p className="text-xs text-muted-foreground">{description}</p>}
      </div>
      <div className="panel flex flex-col divide-y divide-border">
        {children}
      </div>
      {footer && <div className="px-1 text-xs leading-relaxed text-muted-foreground">{footer}</div>}
    </section>
  );
}

/**
 * One setting: its name and a short explanation on the left, the control on
 * the right. Extra controls that belong to it (revealed when it is on, for
 * example) go in `children`, below.
 */
export function SettingRow({
  label,
  htmlFor,
  description,
  control,
  children,
  className,
}: {
  label: ReactNode;
  htmlFor?: string;
  description?: ReactNode;
  control?: ReactNode;
  children?: ReactNode;
  className?: string;
}) {
  return (
    <div className={cn("flex flex-col gap-3 px-5 py-4", className)}>
      <div className="flex items-center justify-between gap-6">
        <div className="flex min-w-0 flex-col gap-1">
          {htmlFor ? (
            <Label htmlFor={htmlFor} className="text-sm leading-snug font-medium">
              {label}
            </Label>
          ) : (
            <span className="text-sm leading-snug font-medium text-foreground">{label}</span>
          )}
          {description && (
            <div className="text-xs leading-relaxed text-muted-foreground">{description}</div>
          )}
        </div>
        {control && <div className="flex shrink-0 items-center gap-2">{control}</div>}
      </div>
      {children}
    </div>
  );
}

/** Settings revealed by the row above them, set apart on a quiet surface. */
export function SettingDetails({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <div className={cn("flex flex-col gap-3 rounded-xl bg-muted p-3.5", className)}>{children}</div>
  );
}

/** A labelled field inside SettingDetails. */
export function DetailField({
  label,
  htmlFor,
  hint,
  children,
  inline = false,
}: {
  label: ReactNode;
  htmlFor?: string;
  hint?: ReactNode;
  children: ReactNode;
  inline?: boolean;
}) {
  if (inline) {
    return (
      <div className="flex items-center justify-between gap-4">
        <div className="flex min-w-0 flex-col gap-0.5">
          <Label htmlFor={htmlFor} className="text-xs font-medium">
            {label}
          </Label>
          {hint && <span className="text-[11px] leading-relaxed text-muted-foreground">{hint}</span>}
        </div>
        <div className="flex shrink-0 items-center gap-2">{children}</div>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-1.5">
      <Label htmlFor={htmlFor} className="text-xs font-medium">
        {label}
      </Label>
      {children}
      {hint && <span className="text-[11px] leading-relaxed text-muted-foreground">{hint}</span>}
    </div>
  );
}
