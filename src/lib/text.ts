export function formatTime(seconds: number) {
  const total = Math.max(0, Math.floor(seconds));
  const minutes = Math.floor(total / 60);
  const rest = total % 60;
  return `${minutes}:${String(rest).padStart(2, "0")}`;
}

/** The first request as the player would have typed it. */
export function firstQuestion(style: string, note: string) {
  const build = style && style !== "Custom" ? `${style} build` : "";
  return [build, note].filter(Boolean).join(": ") || "Best build for this game";
}

/** The lane to show, if there is one. */
export function roleText(position: string, gameMode = "") {
  if (position && position !== "FILL") {
    return position;
  }
  if (gameMode.toUpperCase().includes("ARAM")) {
    return "ARAM";
  }
  return "";
}
