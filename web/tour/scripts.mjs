// Lesson numbers in public Canvas links are one-based.
// biome-ignore format: src/vma.rs reads this array as strict JSON.
export const lessonScripts = [
  "ljhk",
  "dlskdhsj",
  "flakfhaj",
  ";akl; ajh",
  "al'alal'alal",
  "gllkkljhhhjg",
  "sglkljg",
  "galkahj'gdlgalkahjg",
  "ag ag lk g dl ag hj g dl g",
  "a;akl; a;kal; a;jal; a;ajl;",
  "ag sg ;kal; j g 'g ak daah g g"
];

export function lessonNumber(from) {
  const match = /^lesson-([1-9][0-9]*)$/.exec(from);
  const number = match && Number(match[1]);
  return number && number <= lessonScripts.length ? number : null;
}
