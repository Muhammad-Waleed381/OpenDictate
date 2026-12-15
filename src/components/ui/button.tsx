import { Button as ButtonPrimitive } from "@base-ui/react/button"
import { cva, type VariantProps } from "class-variance-authority"

import { cn } from "@/lib/utils"

const buttonVariants = cva(
  "group/button inline-flex shrink-0 cursor-pointer items-center justify-center rounded-full border border-border bg-clip-padding text-sm font-semibold whitespace-nowrap transition-[transform,box-shadow,background-color,border-color,color] duration-200 ease-fluid outline-none select-none active:scale-[0.96] active:duration-75 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background disabled:pointer-events-none disabled:opacity-40 disabled:shadow-none aria-invalid:border-destructive motion-reduce:transform-none [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg]:transition-[color,transform] [&_svg]:duration-200 [&_svg:not([class*='size-'])]:size-4",
  {
    variants: {
      variant: {
        default:
          "border-transparent bg-primary text-primary-foreground shadow-[0_1px_2px_rgb(26_18_64/0.25),0_6px_16px_-8px_rgb(26_18_64/0.55)] hover:-translate-y-px hover:shadow-[0_2px_4px_rgb(26_18_64/0.2),0_12px_24px_-10px_rgb(86_47_247/0.6)] dark:shadow-[0_6px_18px_-8px_rgb(165_148_255/0.55)]",
        outline:
          "border-border bg-card text-foreground shadow-[0_1px_2px_rgb(26_18_64/0.07)] hover:-translate-y-px hover:border-brand/45 hover:text-brand hover:shadow-[0_8px_18px_-10px_rgb(86_47_247/0.55)] dark:border-input dark:hover:border-brand/60",
        secondary:
          "border-transparent bg-brand/10 text-brand hover:bg-brand/16",
        ghost:
          "border-transparent bg-transparent text-foreground shadow-none hover:bg-brand/8 hover:text-brand",
        destructive:
          "border-transparent bg-destructive text-destructive-foreground shadow-[0_6px_16px_-8px_rgb(200_30_50/0.6)] hover:-translate-y-px hover:bg-destructive/92",
        link: "border-transparent bg-transparent text-primary underline-offset-4 hover:underline shadow-none",
      },
      size: {
        default:
          "h-9 gap-1.5 px-4 has-data-[icon=inline-end]:pr-3 has-data-[icon=inline-start]:pl-3",
        xs: "h-6 gap-1 px-2 text-xs in-data-[slot=button-group]:rounded-full has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 [&_svg:not([class*='size-'])]:size-3",
        sm: "h-8 gap-1.5 px-3.5 text-xs in-data-[slot=button-group]:rounded-full has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2 [&_svg:not([class*='size-'])]:size-3.5",
        lg: "h-11 gap-1.5 px-5 text-base has-data-[icon=inline-end]:pr-4 has-data-[icon=inline-start]:pl-4",
        icon: "size-9 p-0",
        "icon-xs": "size-6 p-0 in-data-[slot=button-group]:rounded-lg [&_svg:not([class*='size-'])]:size-3",
        "icon-sm": "size-7 p-0 in-data-[slot=button-group]:rounded-lg",
        "icon-lg": "size-11 p-0",
      },
    },
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  }
)

function Button({
  className,
  variant = "default",
  size = "default",
  ...props
}: ButtonPrimitive.Props & VariantProps<typeof buttonVariants>) {
  return (
    <ButtonPrimitive
      data-slot="button"
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  )
}

export { Button, buttonVariants }
