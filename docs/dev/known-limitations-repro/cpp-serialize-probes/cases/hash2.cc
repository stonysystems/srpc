#include "pre.inc"
int main() {
  std::printf("HM<i32,i32> ser=%d de=%d\n", (int)srpc::has_Serialize<rusty::HashMap<int32_t,int32_t>>, (int)srpc::has_Deserialize<rusty::HashMap<int32_t,int32_t>>);
  std::printf("HS<string> ser=%d de=%d\n", (int)srpc::has_Serialize<rusty::HashSet<std::string>>, (int)srpc::has_Deserialize<rusty::HashSet<std::string>>);
  std::printf("HM<string,string> ser=%d de=%d\n", (int)srpc::has_Serialize<rusty::HashMap<std::string,std::string>>, (int)srpc::has_Deserialize<rusty::HashMap<std::string,std::string>>);
  std::printf("HS<i64> ser=%d de=%d\n", (int)srpc::has_Serialize<rusty::HashSet<int64_t>>, (int)srpc::has_Deserialize<rusty::HashSet<int64_t>>); }
