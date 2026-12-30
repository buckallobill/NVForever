# Vehicle settings for code mods

[design] The existing vehicle API gains the following choices under `vehicles.control`.

- API 0.2 lets a definition specify scale from 0.001 to 1000 and forward along either sign of X or Z. For partial settings, front and rear left wheel markers supply the missing convention. A span between 0.2 and 15 suggests scale 70. Without a request the existing placement stays unchanged.
- The use prompt accepts default, hidden or a nonblank label up to 160 bytes without control characters. Activation stays with the mod.
- The host can limit propulsion (including VTOL lift) to a fraction from 0 to 1 and exclude up to 64 references from a vehicle's body contacts and wheel rays. The defaults are full power and no exclusions.
- The model, prompt, power and pass-through setters report an error if the callback's command queue is full.
- Keep raw wheel materials until a surface query asks for classification and a vote. Grounded wheels vote for road, dirt, rock or sand in wheel order. Luau requests the separate Wasm query only when the second state argument is the boolean `true`.
- API 0.4 reports local steering from −1 to 1, positive right and zero without a driver.

[design] Use the larger absolute X or Z separation of wheel_fl and wheel_rl. A positive X separation larger than the absolute Z separation implies +X forward. Otherwise use −Z. The fallback scale is 1. Changing these model coordinates leaves the chassis and seats in game units.

[design] For material codes below 128 take the remainder modulo 32. Treat 2 and 4 as dirt, 10 and 19 as rock, 18 as sand and other or missing codes as road. First grounded wheel wins ties. Report road when no wheel is grounded. These are effect categories, with no change to traction.
