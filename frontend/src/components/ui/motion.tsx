import { useReducedMotionPreference } from "@/hooks/use-reduced-motion";
/* eslint-disable react-refresh/only-export-components */
import { motion, LayoutGroup, type Variants, type Transition, type HTMLMotionProps } from "framer-motion";
import { createContext, forwardRef, useContext, type ReactNode, type ComponentProps } from "react";

// Spring presets — Apple-style non-linear physics
export const springs = {
  snappy: { type: "spring", stiffness: 500, damping: 30 },
  smooth: { type: "spring", stiffness: 300, damping: 30 },
  bouncy: { type: "spring", stiffness: 400, damping: 15 },
  gentle: { type: "spring", stiffness: 200, damping: 24 },
  exit: { type: "spring", stiffness: 300, damping: 35 },
} as const;

// Easing functions - non-linear for smooth feel
export const easings = {
  easeOutExpo: [0.16, 1, 0.3, 1],
  easeOutQuart: [0.25, 1, 0.5, 1],
  easeOutBack: [0.34, 1.56, 0.64, 1],
  easeInOutQuart: [0.76, 0, 0.24, 1],
  spring: { type: "spring", stiffness: 300, damping: 30 },
} as const;

// Common transitions
export const transitions = {
  fast: { duration: 0.15, ease: easings.easeOutExpo },
  normal: { duration: 0.25, ease: easings.easeOutExpo },
  slow: { duration: 0.4, ease: easings.easeOutExpo },
  spring: { type: "spring", stiffness: 400, damping: 30 },
  springBounce: { type: "spring", stiffness: 300, damping: 20 },
} as const;

// Page transition variants
export const pageVariants: Variants = {
  initial: { opacity: 0, y: 12 },
  animate: { opacity: 1, y: 0 },
  exit: { opacity: 0, y: -12 },
};

// Fade variants
export const fadeVariants: Variants = {
  initial: { opacity: 0 },
  animate: { opacity: 1 },
  exit: { opacity: 0 },
};

// Scale fade variants
export const scaleFadeVariants: Variants = {
  initial: { opacity: 0, scale: 0.95 },
  animate: { opacity: 1, scale: 1 },
  exit: { opacity: 0, scale: 0.95 },
};
// Slide up variants
export const slideUpVariants: Variants = {
  initial: { opacity: 0, y: 20 },
  animate: { opacity: 1, y: 0 },
  exit: { opacity: 0, y: 20 },
};

// Stagger container variants
export const staggerContainerVariants: Variants = {
  initial: {},
  animate: {
    transition: {
      staggerChildren: 0.05,
      delayChildren: 0.1,
    },
  },
};

// Stagger item variants
export const staggerItemVariants: Variants = {
  initial: { opacity: 0, y: 10 },
  animate: { opacity: 1, y: 0 },
};

const reducedPageVariants: Variants = {
  initial: { opacity: 0 },
  animate: { opacity: 1 },
  exit: { opacity: 0 },
};

const reducedStaggerContainerVariants: Variants = {
  initial: {},
  animate: {},
};

const reducedStaggerItemVariants: Variants = {
  initial: { opacity: 0 },
  animate: { opacity: 1 },
};

const reducedTransition: Transition = { duration: 0 };
// Route shells wrap Suspense in PageWrapper so a lazy chunk resolving into a
// page that also renders PageWrapper does not restart the enter motion.
const PageMotionContext = createContext(false);

// Page wrapper component
interface PageWrapperProps {
  children: ReactNode;
  className?: string;
  /** Skip the enter fade. Fill-height pages must paint immediately. */
  instant?: boolean;
}

// Framer Motion 12 cancels WAAPI opacity animations onfinish before frame.render
// commits inline opacity: 1, leaving a single opacity: 0 frame at animation end.
// Passing onUpdate keeps opacity on the same JS frame loop that already drives y.
const keepOpacityInFrameLoop = () => {};

const AnimatedPageWrapper = forwardRef<HTMLDivElement, PageWrapperProps>(
  ({ children, className = "", instant = false }, ref) => {
    const shouldReduceMotion = useReducedMotionPreference();

    return (
      <PageMotionContext.Provider value={true}>
        <motion.div
          ref={ref}
          initial={instant ? false : "initial"}
          animate="animate"
          exit="exit"
          variants={shouldReduceMotion ? reducedPageVariants : pageVariants}
          transition={shouldReduceMotion ? reducedTransition : springs.smooth}
          onUpdate={instant || shouldReduceMotion ? undefined : keepOpacityInFrameLoop}
          className={className}
        >
          {children}
        </motion.div>
      </PageMotionContext.Provider>
    );
  }
);
AnimatedPageWrapper.displayName = "AnimatedPageWrapper";

export const PageWrapper = forwardRef<HTMLDivElement, PageWrapperProps>(
  (props, ref) => {
    const managedByRoute = useContext(PageMotionContext);
    if (managedByRoute) {
      return (
        <div ref={ref} className={props.className || undefined}>
          {props.children}
        </div>
      );
    }
    return <AnimatedPageWrapper ref={ref} {...props} />;
  }
);
PageWrapper.displayName = "PageWrapper";

// Fade in component
interface FadeInProps {
  children: ReactNode;
  className?: string;
  delay?: number;
}

export const FadeIn = forwardRef<HTMLDivElement, FadeInProps>(
  ({ children, className = "", delay = 0 }, ref) => {
    const shouldReduceMotion = useReducedMotionPreference();

    return (
      <motion.div
        ref={ref}
        initial={{ opacity: 0 }}
        animate={{ opacity: 1 }}
        transition={shouldReduceMotion ? reducedTransition : { ...transitions.normal, delay }}
        className={className}
      >
        {children}
      </motion.div>
    );
  }
);
FadeIn.displayName = "FadeIn";
// Slide up component
interface SlideUpProps {
  children: ReactNode;
  className?: string;
  delay?: number;
}

export const SlideUp = forwardRef<HTMLDivElement, SlideUpProps>(
  ({ children, className = "", delay = 0 }, ref) => {
    const shouldReduceMotion = useReducedMotionPreference();

    return (
      <motion.div
        ref={ref}
        initial={shouldReduceMotion ? { opacity: 0 } : { opacity: 0, y: 16 }}
        animate={shouldReduceMotion ? { opacity: 1 } : { opacity: 1, y: 0 }}
        transition={shouldReduceMotion ? reducedTransition : { ...springs.smooth, delay }}
        className={className}
      >
        {children}
      </motion.div>
    );
  }
);
SlideUp.displayName = "SlideUp";

// Scale in component
interface ScaleInProps {
  children: ReactNode;
  className?: string;
  delay?: number;
}

export const ScaleIn = forwardRef<HTMLDivElement, ScaleInProps>(
  ({ children, className = "", delay = 0 }, ref) => {
    const shouldReduceMotion = useReducedMotionPreference();

    return (
      <motion.div
        ref={ref}
        initial={shouldReduceMotion ? { opacity: 0 } : { opacity: 0, scale: 0.9 }}
        animate={shouldReduceMotion ? { opacity: 1 } : { opacity: 1, scale: 1 }}
        transition={shouldReduceMotion ? reducedTransition : { ...springs.bouncy, delay }}
        className={className}
      >
        {children}
      </motion.div>
    );
  }
);
ScaleIn.displayName = "ScaleIn";
// Stagger list component
interface StaggerListProps {
  children: ReactNode;
  className?: string;
}

export const StaggerList = forwardRef<HTMLDivElement, StaggerListProps>(
  ({ children, className = "" }, ref) => {
    const shouldReduceMotion = useReducedMotionPreference();

    return (
      <motion.div
        ref={ref}
        initial="initial"
        animate="animate"
        variants={shouldReduceMotion ? reducedStaggerContainerVariants : staggerContainerVariants}
        className={className}
      >
        {children}
      </motion.div>
    );
  }
);
StaggerList.displayName = "StaggerList";

// Stagger item component
interface StaggerItemProps {
  children: ReactNode;
  className?: string;
}

export const StaggerItem = forwardRef<HTMLDivElement, StaggerItemProps>(
  ({ children, className = "" }, ref) => {
    const shouldReduceMotion = useReducedMotionPreference();

    return (
      <motion.div
        ref={ref}
        variants={shouldReduceMotion ? reducedStaggerItemVariants : staggerItemVariants}
        transition={shouldReduceMotion ? reducedTransition : springs.smooth}
        className={className}
      >
        {children}
      </motion.div>
    );
  }
);
StaggerItem.displayName = "StaggerItem";

// Animated card component with hover effects
interface AnimatedCardProps extends ComponentProps<typeof motion.div> {
  children: ReactNode;
  className?: string;
  hoverScale?: number;
}

export const AnimatedCard = forwardRef<HTMLDivElement, AnimatedCardProps>(
  ({ children, className = "", hoverScale = 1.02, ...props }, ref) => {
    const shouldReduceMotion = useReducedMotionPreference();

    return (
      <motion.div
        ref={ref}
        whileHover={shouldReduceMotion ? undefined : { scale: hoverScale, y: -2 }}
        whileTap={shouldReduceMotion ? undefined : { scale: 0.98 }}
        transition={shouldReduceMotion ? reducedTransition : springs.snappy}
        className={className}
        {...props}
      >
        {children}
      </motion.div>
    );
  }
);
AnimatedCard.displayName = "AnimatedCard";

// Animated button wrapper. Must forward unconsumed props (DS34c): Radix
// `asChild` triggers (e.g. DialogTrigger) inject their open/close handlers
// into this wrapper, and dropping them silently breaks dialog opening.
type AnimatedButtonProps = HTMLMotionProps<"div">;

export const AnimatedButton = forwardRef<HTMLDivElement, AnimatedButtonProps>(
  ({ children, className = "", ...rest }, ref) => {
    const shouldReduceMotion = useReducedMotionPreference();

    return (
      <motion.div
        ref={ref}
        // framer-motion's tap gesture adds tabindex="0" when none is set, which
        // turns the wrapper into a second Tab stop in front of the button (DS34c).
        tabIndex={-1}
        whileHover={shouldReduceMotion ? undefined : { scale: 1.02 }}
        whileTap={shouldReduceMotion ? undefined : { scale: 0.98 }}
        transition={shouldReduceMotion ? reducedTransition : springs.snappy}
        className={className}
        {...rest}
      >
        {children}
      </motion.div>
    );
  }
);
AnimatedButton.displayName = "AnimatedButton";

// Viewport-triggered reveal animation
interface RevealOnScrollProps {
  children: ReactNode;
  className?: string;
  once?: boolean;
}

export const RevealOnScroll = forwardRef<HTMLDivElement, RevealOnScrollProps>(
  ({ children, className = "", once = true }, ref) => {
    const shouldReduceMotion = useReducedMotionPreference();

    return (
      <motion.div
        ref={ref}
        initial={shouldReduceMotion ? { opacity: 0 } : { opacity: 0, y: 20 }}
        whileInView={shouldReduceMotion ? { opacity: 1 } : { opacity: 1, y: 0 }}
        viewport={{ once, amount: 0.2 }}
        transition={shouldReduceMotion ? reducedTransition : springs.smooth}
        className={className}
      >
        {children}
      </motion.div>
    );
  }
);
RevealOnScroll.displayName = "RevealOnScroll";

// Shared layout tab indicator for animated active-state underlines/pills
interface SharedTabIndicatorProps {
  layoutId: string;
  className?: string;
}

export function SharedTabIndicator({ layoutId, className = "" }: SharedTabIndicatorProps) {
  return (
    <motion.span
      layoutId={layoutId}
      className={className}
      transition={springs.snappy}
    />
  );
}

// Re-export motion utilities
export { motion, LayoutGroup, type Variants, type Transition };
