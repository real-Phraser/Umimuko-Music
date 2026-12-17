/**
 * Launch choreography state matching `Motion.kt`'s `IntroState` and `Modifier.entrance`.
 * Tracks whether the startup intro cover is active, whether the HomeHero moment is
 * still pending, and which entrance keys have already animated this launch.
 */

type Listener = () => void;

let introActive = false;
let heroPending = true;
const listeners = new Set<Listener>();
const playedEntranceKeys = new Set<string>();

function notify() {
  for (const fn of listeners) {
    fn();
  }
}

export const introState = {
  get active(): boolean {
    return introActive;
  },
  get heroPending(): boolean {
    return heroPending;
  },
  setActive(active: boolean) {
    if (introActive === active) return;
    introActive = active;
    notify();
  },
  setHeroPending(pending: boolean) {
    if (heroPending === pending) return;
    heroPending = pending;
    notify();
  },
  hasPlayedEntrance(key: string): boolean {
    return playedEntranceKeys.has(key);
  },
  markEntrancePlayed(key: string) {
    playedEntranceKeys.add(key);
  },
  subscribe(listener: Listener): () => void {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  },
};
