export const SPRING_PILL = {
  type: "spring" as const,
  stiffness: 520,
  damping: 34,
  mass: 0.8,
};

export const SPRING_DIALOG = {
  type: "spring" as const,
  stiffness: 460,
  damping: 32,
  mass: 0.85,
};

export const SPRING_MENU = {
  type: "spring" as const,
  stiffness: 560,
  damping: 34,
  mass: 0.7,
};

export const SPRING_ICON = {
  type: "spring" as const,
  stiffness: 600,
  damping: 24,
  mass: 0.6,
};

export const FULLPLAYER_TRANSITION = {
  duration: 0.28,
  ease: [0.22, 1, 0.36, 1] as const,
};
