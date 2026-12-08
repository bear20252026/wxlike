/** 动态（原朋友圈）组本地演示数据；品牌中性化，不出现真实品牌名。 */

export interface MomentComment {
  who: string;
  text: string;
}

export interface MomentPost {
  id: string;
  author: string;
  avatarName: string;
  text: string;
  imageCount: number;
  time: string;
  likes: string[];
  comments: MomentComment[];
}

export const MOMENTS_POSTS: MomentPost[] = [
  {
    id: "m1",
    author: "~ 卢 ~",
    avatarName: "卢",
    text: "希望你认识我以后，每一颗入口的橙子，都是山间清泉养出来的天然甜，健康无添加，而不是带着激素增甜、催熟增色的味道！",
    imageCount: 3,
    time: "7分钟前",
    likes: [],
    comments: [
      { who: "张宇婷", text: "看着就很有食欲" },
      { who: "Bear", text: "已下单，期待到货" },
    ],
  },
  {
    id: "m2",
    author: "大陈老师13277983097",
    avatarName: "陈",
    text: "2027新版《核心考点》八下已出！新增122道区卷新题\n寒假刷题营：老师带刷 + 20天批改 + 全书视频 + 全学期答疑\n光有书没人盯等于白买，有人教、有人改、有人盯\n499拼团含新书，报名送春季大灶课",
    imageCount: 0,
    time: "2小时前",
    likes: ["陈胜", "林曦"],
    comments: [],
  },
  {
    id: "m3",
    author: "Bear",
    avatarName: "Bear",
    text: "把 Windows 版的动态页按基线重做了一遍，封面、九宫格、点赞评论都在，窄窗单列不塌。",
    imageCount: 0,
    time: "昨天 21:40",
    likes: ["张宇婷", "王刚", "文仔"],
    comments: [{ who: "陈胜", text: "深色层级正确，赞一个" }],
  },
];
