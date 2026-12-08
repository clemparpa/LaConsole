import ms from "ms";

/** Durée lisible : `humanize(90000)` donne `"2m"`. */
export function humanize(milliseconds) {
  return ms(milliseconds);
}

/** Durée en millisecondes : `parse("1h")` donne `3600000`. */
export function parse(text) {
  const value = ms(text);
  if (value === undefined) {
    throw new Error(`durée illisible : ${text}`);
  }
  return value;
}
