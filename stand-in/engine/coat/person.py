"""What differs between a coat for Jason and one for Lucia. The hairs and the drawing module are the same for both.
skin: converted avatar's joint -> game bone that carries it on the coat's own copy of the skeleton. free: leaves nothing else uses, used first."""
import json
from pathlib import Path
H = Path(__file__).resolve().parent
PEOPLE = dict(
    jason=dict(donor="4336a5cf", sex=1, map="27273d60373160da",
               skin=dict(Hips=81, L_Thigh=29, R_Thigh=66, L_Calf=23, R_Calf=60, L_Foot=12, R_Foot=49, Spine2=497, Spine3=497, Spine5=435, L_Clavicle=198, R_Clavicle=406, L_UpperArm=186, R_UpperArm=394, L_Forearm=166, R_Forearm=374, L_Hand=119, R_Hand=327, Neck0=318, Head=221, L_ForearmRollA=172, L_ForearmRollB=173, R_ForearmRollA=380, R_ForearmRollB=381),
               free=[102, 103, 229, 227, 228, 225, 230, 226, 231, 244, 245, 155, 156, 157, 158, 159, 160, 161, 363, 364, 365, 366, 367, 368, 369]),
    lucia=dict(donor="28948af1", sex=2, map="c30393e5c8e08503",
               skin=dict(Hips=79, L_Thigh=28, R_Thigh=64, L_Calf=22, R_Calf=58, L_Foot=12, R_Foot=48, Spine2=530, Spine3=530, Spine5=456, L_Clavicle=199, R_Clavicle=424, L_UpperArm=187, R_UpperArm=412, L_Forearm=164, R_Forearm=389, L_Hand=117, R_Hand=342, Neck0=333, Head=224, L_ForearmRollA=170, L_ForearmRollB=171, R_ForearmRollA=405, R_ForearmRollB=394),
               free=[81, 103, 230, 228, 229, 226, 231, 227, 232, 250, 251, 153, 155, 157, 154, 156, 158, 159, 378, 380, 382, 379, 381, 383, 384]))


def table(who): return json.loads((H / ("table.json" if who == "jason" else "table_lucia.json")).read_text())
def bones(who): return {int(b): int(k, 16) for b, k in json.loads((H / ("bones_%s.json" % who)).read_text()).items()}
def leaves(who): return json.loads((H / ("free.json" if who == "jason" else "free_lucia.json")).read_text())
