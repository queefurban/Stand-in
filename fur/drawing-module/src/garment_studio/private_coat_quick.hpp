// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
namespace mgs::private_coat_quick {
enum class Decision { Wait, Cancel, Keep };
struct Input {
 bool active, ownerCurrent, draftCurrent, sourceComplete, exclusiveChoice, ownFitConfirmed, hasInput;
 double age;
};
constexpr Decision decide(Input in) {
 if (!in.active || !in.ownerCurrent || !in.draftCurrent || !in.sourceComplete || !in.exclusiveChoice ||
     in.hasInput || !(in.age>=0) || in.age>12.) return Decision::Cancel;
 return in.ownFitConfirmed?Decision::Keep:Decision::Wait;
}
}
