;; Synthetic component for the live gameplay hooks. It verifies the input IDs
;; and changes VATS chance, landing damage and barter price (doubled) to different
;; values.
(component
  (import "nvforever:api/types@0.1.0" (instance $types
    (type $code (enum "not-found" "wrong-type" "not-loaded" "invalid-arg" "denied" "wrong-stage" "failed"))
    (export "error-code" (type $error-code (eq $code)))
    (type $err (record (field "code" $error-code) (field "message" string)))
    (export "error" (type (eq $err)))))
  (alias export $types "error" (type $error))
  (import "nvforever:api/hooks@0.1.0" (instance $hooks
    (type $enum (enum "damage" "hit-chance" "barter-price" "xp-reward" "loot-roll" "fall-damage"))
    (export "hook" (type $hook-type (eq $enum)))
    (export "register" (func (param "h" $hook-type) (result (result (error $error)))))))
  (alias export $hooks "hook" (type $hook))
  (core module $mem
    (memory (export "memory") 1)
    (func (export "realloc") (param i32 i32 i32 i32) (result i32) i32.const 256))
  (core instance $abi (instantiate $mem))
  (alias core export $abi "memory" (core memory $memory))
  (alias core export $abi "realloc" (core func $realloc))
  (core func $register (canon lower (func $hooks "register") (memory $memory) (realloc $realloc)))
  (core module $guest
    (import "abi" "memory" (memory 1))
    (import "abi" "register" (func $register (param i32 i32)))
    (func (export "init") (result i32)
      i32.const 1 i32.const 64 call $register
      i32.const 64 i32.load8_u if unreachable end
      i32.const 5 i32.const 64 call $register
      i32.const 64 i32.load8_u if unreachable end
      i32.const 2 i32.const 64 call $register
      i32.const 64 i32.load8_u if unreachable end
      i32.const 0)
    (func (export "shutdown"))
    (func (export "hook") (param $kind i32) (param $input i32) (param $len i32) (result i32)
      i32.const 128 i32.const 1 i32.store8
      local.get $kind i32.const 1 i32.eq
      if
        local.get $input i32.load offset=9 i32.const 20 i32.ne if unreachable end
        local.get $len i32.const 17 i32.ne if unreachable end
        local.get $input i32.load offset=13 i32.const 14 i32.ne if unreachable end
        i32.const 128 f64.const 37.5 f64.store offset=1
      else
        local.get $kind i32.const 5 i32.eq
        if
          local.get $input i32.load offset=9 i32.const 20 i32.ne if unreachable end
          local.get $len i32.const 13 i32.ne if unreachable end
          i32.const 128 f64.const 12.25 f64.store offset=1
        else
          local.get $kind i32.const 2 i32.ne if unreachable end
          local.get $len i32.const 18 i32.ne if unreachable end
          i32.const 128
          local.get $input f64.load offset=1
          f64.const 2
          f64.mul
          f64.store offset=1
        end
      end
      i32.const 144 i32.const 128 i32.store
      i32.const 148 i32.const 9 i32.store
      i32.const 144))
  (core instance $host (export "memory" (memory $memory)) (export "register" (func $register)))
  (core instance $instance (instantiate $guest (with "abi" (instance $host))))
  (func (export "init") (result (result (error string)))
    (canon lift (core func $instance "init") (memory $memory)))
  (func (export "on-shutdown") (canon lift (core func $instance "shutdown")))
  (func (export "on-hook") (param "h" $hook) (param "input" (list u8)) (result (list u8))
    (canon lift (core func $instance "hook") (memory $memory) (realloc $realloc))))
