/**
 * Marks of clients that the installed `@lobehub/icons` does not have, in one color.
 * They belong to their projects and only name them here.
 */
export type Mark = { viewBox: string; path: string };

// Lobe Icons 1.107.0, MIT: https://github.com/lobehub/lobe-icons
export const ANTIGRAVITY: Mark = {
  viewBox: "0 0 24 24",
  path: "M21.751 22.607c1.34 1.005 3.35.335 1.508-1.508C17.73 15.74 18.904 1 12.037 1 5.17 1 6.342 15.74.815 21.1c-2.01 2.009.167 2.511 1.507 1.506 5.192-3.517 4.857-9.714 9.715-9.714 4.857 0 4.522 6.197 9.714 9.715z",
};
export const OPENCODE: Mark = {
  viewBox: "0 0 24 24",
  path: "M16 6H8v12h8V6zm4 16H4V2h16v20z",
};
export const PI: Mark = {
  viewBox: "0 0 24 24",
  path: "M1 1h16.5v11H12v5.5H6.5V23H1V1zm5.5 5.5V12H12V6.5H6.5z M17.5 12H23v11h-5.5V12z",
};
/** ZCode shows the mark of Z.ai as its own. */
export const ZAI: Mark = {
  viewBox: "0 0 24 24",
  path: "M12.105 2L9.927 4.953H.653L2.83 2h9.276zM23.254 19.048L21.078 22h-9.242l2.174-2.952h9.244zM24 2L9.264 22H0L14.736 2H24z",
};

// Oh My Pi, MIT: https://github.com/can1357/oh-my-pi/blob/main/site/public/favicon.svg
export const OMP: Mark = {
  viewBox: "8 10.5 49 49",
  path: "M10 14h45v9h-9v33h-9V23h-9v22h-9V23h-9z",
};

// The letters of the logo on https://fx.sh. The project is Apache-2.0, its repository has no logo file.
export const FX: Mark = {
  viewBox: "160 -6 168 168",
  path: "M237.89 0C243.18 0 249.38 1.42 253.03 3.07L255.09 4.01L250.08 18.63L247.68 17.75C244.9 16.72 241.94 15.8 238.49 15.8C234.98 15.8 232.79 16.56 231.08 18.32C229.23 20.23 227.63 23.64 226.23 29.76L226.23 29.76L226.23 29.76L225.14 34.85H241.67L260.43 34.95L260.69 34.95L260.84 35.17L278.85 61.63L296.74 34.95H320.87L291.68 76.74L322.1 119.75H299.33L299.18 119.55L241.14 40.48L239.35 49.4H222.07L205.69 127.21C203.93 135.71 201.19 142.84 196.78 147.87C192.27 153.01 186.2 155.75 178.34 155.75C174.18 155.75 170.75 155.11 167.91 154.11L166.24 153.52V137.18L166.9 137.4L169.53 138.28C172.18 139.16 174.41 139.8 177.14 139.8C178.53 139.8 179.7 139.53 180.73 138.98C181.76 138.43 182.68 137.6 183.52 136.44C185.3 133.99 186.72 130.13 187.9 124.67L203.76 49.4H189.87L191.76 39.44L192.04 39.35L206.82 34.47L208.15 28.64C210.52 18.21 213.77 10.94 218.71 6.32C223.74 1.61 230.13 0 237.89 0ZM273.99 99.08L260.07 120.25H234.54L261 82.02L273.99 99.08Z",
};
