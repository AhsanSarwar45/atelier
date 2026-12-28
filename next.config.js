const { display } = require('./scripts/product-name.js');

/** @type {import('next').NextConfig} */
const nextConfig = {
  output: 'export',
  // The screens are not allowed to type the product's name: it is read out of
  // `server/src/identity.rs` at build time and inlined here, so a rename is
  // still one edit in one file (bw-8um.3.16).
  env: {
    NEXT_PUBLIC_PRODUCT_NAME: display,
  },
  images: {
    unoptimized: true,
  },
  eslint: {
    ignoreDuringBuilds: true,
  },
  webpack: (config, { dev, isServer }) => {
    if (!dev && !isServer) {
      // The root layout is on every page. One chunk holds the modules it shares
      // with the pages, so no page loads a second copy of them. Without this,
      // webpack copies a shared group that is under its 20 KB minimum.
      config.optimization.splitChunks.cacheGroups.layout = {
        name: 'layout-shared',
        chunks: 'all',
        minChunks: 2,
        priority: 20,
        enforce: true,
        test: (module, { chunkGraph }) =>
          module.type.startsWith('javascript/') &&
          chunkGraph.getModuleChunks(module).some((chunk) => chunk.name === 'app/layout'),
      };
    }
    // RENDER_NAMES=1 keeps component names in the built screens, so a render
    // count (tests/e2e/chat-render-counts.spec.ts) can say what ran.
    if (process.env.RENDER_NAMES) config.optimization.minimize = false;
    return config;
  },
};

module.exports = nextConfig;
