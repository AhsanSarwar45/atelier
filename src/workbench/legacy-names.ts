/**
 * Names that older builds wrote to browser storage and that have since been
 * renamed. Each is read once and moved to its current name. No other module
 * refers to the old names.
 */

/** The IndexedDB database that stored unsent draft images. It is now `workbench-unsent-images`. */
export const OLD_UNSENT_IMAGES_DATABASE = 'workbench-unsent-pictures';
