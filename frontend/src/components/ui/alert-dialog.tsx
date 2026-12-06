import { useReducedMotionPreference } from "@/hooks/use-reduced-motion"
import * as React from "react"
import * as AlertDialogPrimitive from "@radix-ui/react-alert-dialog"

import { easings, motion } from "@/components/ui/motion"
import { cn } from "@/lib/utils"
import { buttonVariants } from "@/components/ui/button"
import { useReturnFocus } from "@/components/ui/use-return-focus"

type AlertDialogProps = React.ComponentPropsWithoutRef<
  typeof AlertDialogPrimitive.Root
>

type AlertDialogStateContextValue = {
  open: boolean
}

const AlertDialogStateContext =
  React.createContext<AlertDialogStateContextValue | null>(null)

const useAlertDialogState = () => {
  const context = React.useContext(AlertDialogStateContext)

  if (!context) {
    throw new Error("AlertDialog components must be used within <AlertDialog>")
  }

  return context
}

const AlertDialog = ({
  open: openProp,
  defaultOpen,
  onOpenChange,
  children,
  ...props
}: AlertDialogProps) => {
  const isControlled = openProp !== undefined
  const [uncontrolledOpen, setUncontrolledOpen] = React.useState(
    defaultOpen ?? false,
  )
  const open = isControlled ? openProp : uncontrolledOpen

  const handleOpenChange = React.useCallback(
    (nextOpen: boolean) => {
      if (!isControlled) {
        setUncontrolledOpen(nextOpen)
      }

      onOpenChange?.(nextOpen)
    },
    [isControlled, onOpenChange],
  )

  return (
    <AlertDialogStateContext.Provider value={{ open }}>
      <AlertDialogPrimitive.Root
        open={open}
        defaultOpen={defaultOpen}
        onOpenChange={handleOpenChange}
        {...props}
      >
        {children}
      </AlertDialogPrimitive.Root>
    </AlertDialogStateContext.Provider>
  )
}

const AlertDialogTrigger = AlertDialogPrimitive.Trigger

const AlertDialogPortal = AlertDialogPrimitive.Portal

const AlertDialogOverlay = React.forwardRef<
  React.ElementRef<typeof AlertDialogPrimitive.Overlay>,
  React.ComponentPropsWithoutRef<typeof AlertDialogPrimitive.Overlay>
>(({ className, ...props }, ref) => (
  <AlertDialogPrimitive.Overlay
    className={cn("fixed inset-0 z-50 bg-black/80", className)}
    {...props}
    ref={ref}
  />
))
AlertDialogOverlay.displayName = AlertDialogPrimitive.Overlay.displayName

const AlertDialogContent = React.forwardRef<
  React.ElementRef<typeof AlertDialogPrimitive.Content>,
  React.ComponentPropsWithoutRef<typeof AlertDialogPrimitive.Content>
>(({ className, children, onOpenAutoFocus, onCloseAutoFocus, ...props }, ref) => {
  const { open } = useAlertDialogState()
  const reduced = useReducedMotionPreference()
  const returnFocus = useReturnFocus(onOpenAutoFocus, onCloseAutoFocus)
  const touchScrollStyle: React.CSSProperties = {
    WebkitOverflowScrolling: "touch",
  }

  return (
    <AlertDialogPortal>
      {open ? (
        <>
          <AlertDialogPrimitive.Overlay className="fixed inset-0 z-50 bg-black/80" />
          <div className="fixed inset-0 z-50 overflow-y-auto overscroll-contain scrollbar-gutter-both p-4 sm:p-6">
            <div className="flex min-h-full items-start justify-center sm:items-center">
              <AlertDialogPrimitive.Content
                ref={ref}
                {...props}
                onOpenAutoFocus={returnFocus.onOpenAutoFocus}
                onCloseAutoFocus={returnFocus.onCloseAutoFocus}
                style={touchScrollStyle}
                className={cn(
                  "relative z-50 flex w-full max-w-lg flex-col overflow-y-auto overscroll-contain border bg-background p-6 shadow-lg sm:rounded-lg",
                  className,
                )}
              >
                <motion.div
                  initial={
                    reduced
                      ? { opacity: 0 }
                      : { opacity: 0, scale: 0.96, y: 12 }
                  }
                  animate={{
                    opacity: 1,
                    scale: 1,
                    y: 0,
                    transition: { duration: 0.24, ease: easings.easeOutExpo },
                  }}
                  className="flex min-h-0 flex-col gap-4"
                >
                  <motion.div
                    initial={reduced ? { opacity: 0 } : { opacity: 0, y: 8 }}
                    animate={{
                      opacity: 1,
                      y: 0,
                      transition: {
                        duration: 0.2,
                        ease: easings.easeOutExpo,
                        delay: 0.03,
                      },
                    }}
                    className="flex min-h-0 flex-col gap-4"
                  >
                    {children}
                  </motion.div>
                </motion.div>
              </AlertDialogPrimitive.Content>
            </div>
          </div>
        </>
      ) : null}
    </AlertDialogPortal>
  )
})
AlertDialogContent.displayName = AlertDialogPrimitive.Content.displayName

const AlertDialogHeader = ({
  className,
  ...props
}: React.HTMLAttributes<HTMLDivElement>) => (
  <div
    className={cn(
      "flex flex-col space-y-2 text-center sm:text-left",
      className,
    )}
    {...props}
  />
)
AlertDialogHeader.displayName = "AlertDialogHeader"

const AlertDialogFooter = ({
  className,
  ...props
}: React.HTMLAttributes<HTMLDivElement>) => (
  <div
    className={cn(
      "flex flex-col-reverse sm:flex-row sm:justify-end sm:space-x-2",
      className,
    )}
    {...props}
  />
)
AlertDialogFooter.displayName = "AlertDialogFooter"

const AlertDialogTitle = React.forwardRef<
  React.ElementRef<typeof AlertDialogPrimitive.Title>,
  React.ComponentPropsWithoutRef<typeof AlertDialogPrimitive.Title>
>(({ className, ...props }, ref) => (
  <AlertDialogPrimitive.Title
    ref={ref}
    className={cn("text-lg font-semibold", className)}
    {...props}
  />
))
AlertDialogTitle.displayName = AlertDialogPrimitive.Title.displayName

const AlertDialogDescription = React.forwardRef<
  React.ElementRef<typeof AlertDialogPrimitive.Description>,
  React.ComponentPropsWithoutRef<typeof AlertDialogPrimitive.Description>
>(({ className, ...props }, ref) => (
  <AlertDialogPrimitive.Description
    ref={ref}
    className={cn("text-sm text-muted-foreground", className)}
    {...props}
  />
))
AlertDialogDescription.displayName =
  AlertDialogPrimitive.Description.displayName

const AlertDialogAction = React.forwardRef<
  React.ElementRef<typeof AlertDialogPrimitive.Action>,
  React.ComponentPropsWithoutRef<typeof AlertDialogPrimitive.Action>
>(({ className, ...props }, ref) => (
  <AlertDialogPrimitive.Action
    ref={ref}
    className={cn(buttonVariants(), className)}
    {...props}
  />
))
AlertDialogAction.displayName = AlertDialogPrimitive.Action.displayName

const AlertDialogCancel = React.forwardRef<
  React.ElementRef<typeof AlertDialogPrimitive.Cancel>,
  React.ComponentPropsWithoutRef<typeof AlertDialogPrimitive.Cancel>
>(({ className, ...props }, ref) => (
  <AlertDialogPrimitive.Cancel
    ref={ref}
    className={cn(
      buttonVariants({ variant: "outline" }),
      "mt-2 sm:mt-0",
      className,
    )}
    {...props}
  />
))
AlertDialogCancel.displayName = AlertDialogPrimitive.Cancel.displayName

export {
  AlertDialog,
  AlertDialogPortal,
  AlertDialogOverlay,
  AlertDialogTrigger,
  AlertDialogContent,
  AlertDialogHeader,
  AlertDialogFooter,
  AlertDialogTitle,
  AlertDialogDescription,
  AlertDialogAction,
  AlertDialogCancel,
}
