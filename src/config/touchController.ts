export const BUTTON_LABELS = {
  a: "A", b: "B", x: "X", y: "Y", lb: "LB", rb: "RB", lt: "LT", rt: "RT",
  up: "▲", down: "▼", left: "◀", right: "▶", view: "View", menu: "Menu", l3: "L3", r3: "R3",
} as const;

export type Button = keyof typeof BUTTON_LABELS;
export type Stick = "left" | "right";
export type Control = Button | "leftStick" | "rightStick";
export type Point = [number, number];
export type Placement = { x?: number; y?: number; scale?: number; hidden?: boolean };
export type ControllerLayout = {
  preset: "default" | "mirrored";
  opacity?: number;
  placements: Partial<Record<Control, Placement>>;
  bindings: Partial<Record<Button, Button>>;
  swapSticks: boolean;
};

export function defaultLayout(preset: ControllerLayout["preset"] = "default"): ControllerLayout {
  return { preset, placements: {}, bindings: {}, swapSticks: false };
}

export const BUTTONS = Object.keys(BUTTON_LABELS) as Button[];
export const CONTROLS: Control[] = ["leftStick", "rightStick", ...BUTTONS];
export const isStick = (id: Control): id is "leftStick" | "rightStick" =>
  id === "leftStick" || id === "rightStick";

/*
 * Default spots are offsets from a screen corner in button widths, so each
 * cluster keeps its shape at every controller size. CSS caps the button width
 * so the clusters still fit the stream area (see TouchGamepad.css).
 * [anchor, dx, dy]: dx from the left (bl), right (br) or centre (bc); dy up from the bottom.
 */
export type Anchor = "bl" | "br" | "bc";
export type Spot = [Anchor, number, number];
const spots: Record<Control, [landscape: Spot, portrait: Spot]> = {
  leftStick: [["bl", 2.0, 2.5], ["bl", 2.2, 5.0]],
  rightStick: [["br", 5.1, 1.6], ["br", 2.2, 5.0]],
  up: [["bl", 4.9, 2.55], ["bl", 1.9, 2.85]],
  down: [["bl", 4.9, 0.65], ["bl", 1.9, 0.95]],
  left: [["bl", 3.95, 1.6], ["bl", 0.95, 1.9]],
  right: [["bl", 5.85, 1.6], ["bl", 2.85, 1.9]],
  l3: [["bl", 4.9, 3.6], ["bl", 4.1, 2.4]],
  lb: [["bl", 1.3, 5.0], ["bl", 1.2, 7.0]],
  lt: [["bl", 1.3, 6.0], ["bl", 1.2, 8.0]],
  y: [["br", 2.1, 3.45], ["br", 1.9, 3.05]],
  a: [["br", 2.1, 1.35], ["br", 1.9, 0.95]],
  x: [["br", 3.15, 2.4], ["br", 2.95, 2.0]],
  b: [["br", 1.05, 2.4], ["br", 0.85, 2.0]],
  r3: [["br", 5.1, 3.6], ["br", 4.1, 2.4]],
  rb: [["br", 1.3, 5.0], ["br", 1.2, 7.0]],
  rt: [["br", 1.3, 6.0], ["br", 1.2, 8.0]],
  view: [["bc", -0.8, 0.8], ["bc", -0.8, 5.0]],
  menu: [["bc", 0.8, 0.8], ["bc", 0.8, 5.0]],
};
export function controlName(id: Control): string {
  if (isStick(id)) return id === "leftStick" ? "Left joystick" : "Right joystick";
  if (id === "up" || id === "down" || id === "left" || id === "right") return `D-pad ${id}`;
  return BUTTON_LABELS[id];
}

/** A saved drag position in percent, or the default spot for the layout preset. */
export function controlPosition(id: Control, layout: ControllerLayout, portrait: boolean): Point | Spot {
  const placement = layout.placements[id];
  if (placement?.x !== undefined && placement.y !== undefined) return [placement.x, placement.y];
  const [anchor, dx, dy] = spots[id][portrait ? 1 : 0];
  if (layout.preset !== "mirrored") return [anchor, dx, dy];
  if (anchor === "bc") return ["bc", -dx, dy];
  // Move the D-pad and face buttons as a group so left stays left and X stays beside A.
  const group = /^(up|down|left|right)$/.test(id) ? spots.up : /^[abxy]$/.test(id) ? spots.y : null;
  const center = group ? group[portrait ? 1 : 0][1] : dx;
  return [anchor === "bl" ? "br" : "bl", 2 * center - dx, dy];
}
export const CONTROLLER_LAYOUT_KEY = "vmax.touch-controller.v1";
const bounded = (value: unknown, min: number, max: number) =>
  typeof value === "number" && Number.isFinite(value) ? Math.max(min, Math.min(max, value)) : undefined;

export function loadControllerLayout(): ControllerLayout {
  try {
    const stored = JSON.parse(localStorage.getItem(CONTROLLER_LAYOUT_KEY) ?? "null") as Partial<ControllerLayout> | null;
    if (!stored) return defaultLayout();
    const layout = defaultLayout(stored.preset === "mirrored" ? "mirrored" : "default");
    layout.opacity = bounded(stored.opacity, 20, 100);
    layout.swapSticks = stored.swapSticks === true;
    for (const id of CONTROLS) {
      const placement = stored.placements?.[id];
      if (placement) {
        layout.placements[id] = {
          x: bounded(placement.x, 0, 100), y: bounded(placement.y, 0, 100),
          scale: bounded(placement.scale, 60, 150), hidden: placement.hidden === true,
        };
      }
    }
    for (const id of BUTTONS) {
      const binding = stored.bindings?.[id];
      if (binding && BUTTONS.includes(binding)) layout.bindings[id] = binding;
    }
    return layout;
  } catch {
    return defaultLayout();
  }
}
