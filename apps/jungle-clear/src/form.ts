/**
 * Runs `save` and empties the form with `reset` only when it succeeded, so a
 * refused save keeps what was typed for another try. Returns whether it did.
 */
export async function saveThenReset(save: () => Promise<boolean>, reset: () => void): Promise<boolean> {
  const done = await save();
  if (done) reset();
  return done;
}
