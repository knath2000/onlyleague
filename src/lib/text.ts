export function formatTime(seconds: number) {
  const total = Math.max(0, Math.floor(seconds));
  const minutes = Math.floor(total / 60);
  const rest = total % 60;
  return `${minutes}:${String(rest).padStart(2, "0")}`;
}

export function displayText(text: string) {
  return text
    .replace(/\[([^\]]+)\]\((https?:\/\/[^)]+)\)/g, "$1 ($2)")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/^#{1,6}\s*/gm, "")
    .replace(/`([^`]+)`/g, "$1");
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
